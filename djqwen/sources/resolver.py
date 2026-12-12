"""Quellen-Auflösung und Materialisierung über alle Quellen hinweg (WP2, B1/C3).

Der ``Resolver`` ist der einzige Ort, der weiß, *woher* ein Titel kommt:

* ``resolve(query)`` entscheidet über eine Freitext-/URL-Eingabe und liefert
  den besten Treffer – erst Jellyfin (Score über Schwelle, Bibliothek schlägt
  YouTube), dann Dauer-Cache (C3), dann YouTube-Suche;
* ``search_all`` befragt alle Quellen parallel und gruppiert nach Quelle (B2);
* ``materialize`` ist der ``model.Materializer`` für die Engine (Stream-URL
  bei Jellyfin, Cache-Pfad bei YouTube, Datei bei lokal) und legt zwei
  gleichzeitige Downloads desselben YouTube-Titels zusammen (doppelter Traffic
  war ein Legacy-Ärgernis).

Der Dauer-Cache wird als strukturelles ``CachePort`` (sources/youtube.py)
injiziert, nie als Import von ``djqwen.library`` (tests/test_contracts.py). Alle
Blocker-Arbeit liegt in den Quellen selbst.
"""

from __future__ import annotations

import asyncio
import inspect
import logging
import os
from dataclasses import dataclass
from typing import Callable

from ..model import (Materializer, MediaError, Playable, SourceKind, Track,
                     TrackRef)
from .files import FileSource
from .jellyfin import JellyfinSource
from .match import match_score
from .youtube import YouTubeSource, find_video_id

log = logging.getLogger(__name__)


@dataclass(slots=True)
class ResolverSettings:
    """Auflösungsregeln mit Defaults; Env/Config liefert WP5."""
    jellyfin_min_score: float = 0.5   # ab welchem Match Jellyfin gewinnt (B1)
    default_limit: int = 20           # Treffer pro Quelle bei search_all


class Resolver(Materializer):
    """Verteilt Suchen/Abrufe auf die angemeldeten Quellen.

    Thread-/Task-Kontext: alle Methoden sind async und coroutine-safe; die
    Coalescing-Tabelle ist pro Loop gültig (eine App, ein Loop – so läuft
    DjQwen). ``progress`` wird je nach Quelle aus Thread- oder Loop-Kontext
    aufgerufen und muss auf beides gefasst sein (WP5 hopst in den Loop).
    """

    def __init__(self, *,
                 jellyfin: JellyfinSource | None = None,
                 youtube: YouTubeSource | None = None,
                 files: FileSource | None = None,
                 settings: ResolverSettings | None = None,
                 progress: Callable[..., None] | None = None) -> None:
        """``progress(ref, fraction, state, error)`` – optionaler
        Download-Fortschritt im Format des ``download``-Events:
        ``ref`` = TrackRef-String, ``fraction`` 0..1,
        ``state`` = "running" | "done" | "error", ``error`` = Meldung oder
        None. Der Callback kann aus einem Thread kommen (yt-dlp); WP5 hopst
        damit in den Loop. Wird ein Aufrufer mit nur zwei Argumenten
        ``(track, fraction)`` akzeptiert, bleibt das zulaessig."""
        self.settings = settings or ResolverSettings()
        self.sources: dict[SourceKind, object] = {}
        for src in (jellyfin, youtube, files):
            if src is not None:
                self.sources[src.kind] = src
        self.youtube = youtube
        self.progress = progress
        # Zweistelliges Alt-Callback (track, fraction) erkennen und einhuellen.
        self._legacy_progress = False
        if progress is not None:
            try:
                params = list(inspect.signature(progress).parameters.values())
                positional = [p for p in params
                              if p.kind in (p.POSITIONAL_ONLY, p.POSITIONAL_OR_KEYWORD)]
                has_var_positional = any(p.kind is p.VAR_POSITIONAL for p in params)
                max_args = len(positional) + (99 if has_var_positional else 0)
                self._legacy_progress = 0 < max_args <= 2
            except (TypeError, ValueError):  # kein Signature-Introspektierbar
                pass
        self._pending: dict[str, asyncio.Task] = {}

    # ------------------------------------------------------------ Bestand
    def has(self, kind: SourceKind) -> bool:
        return kind in self.sources

    async def available_sources(self) -> list[SourceKind]:
        """Welche Quellen aktuell erreichbar sind (G2-Diagnose, parallel)."""
        async def probe(kind: SourceKind) -> tuple[SourceKind, bool]:
            try:
                return kind, bool(await self.sources[kind].available())  # type: ignore[attr-defined]
            except Exception:  # noqa: BLE001
                return kind, False
        results = await asyncio.gather(*(probe(k) for k in self.sources))
        return [kind for kind, ok in results if ok]

    # -------------------------------------------------------------- Suche
    async def search_all(self, query: str,
                         limit: int | None = None, *,
                         failed: list[str] | None = None) -> dict[str, list[Track]]:
        """Alle Quellen parallel, gruppiert nach Quellen-Key; eine kaputte
        Quelle liefert eine leere Liste statt den ganzen Aufruf zu kippen."""
        query = (query or "").strip()
        limit = limit or self.settings.default_limit
        if not query:
            return {kind.value: [] for kind in self.sources}

        async def run(kind: SourceKind) -> tuple[str, list[Track]]:
            try:
                tracks = await self.sources[kind].search(query, limit)  # type: ignore[attr-defined]
                return kind.value, list(tracks)
            except MediaError as exc:
                log.info("Suche in %s fehlgeschlagen: %s", kind.value, exc)
                if failed is not None:
                    failed.append(kind.value)
                return kind.value, []
            except Exception:  # noqa: BLE001
                log.exception("Suche in %s unerwartet fehlgeschlagen", kind.value)
                if failed is not None:
                    failed.append(kind.value)
                return kind.value, []

        pairs = await asyncio.gather(*(run(k) for k in self.sources))
        return dict(pairs)

    # ------------------------------------------------------------ Einzelns
    async def get(self, ref: TrackRef) -> Track | None:
        src = self.sources.get(ref.source)
        if src is None:
            return None
        try:
            return await src.get(ref)  # type: ignore[attr-defined]
        except MediaError as exc:
            log.info("Details zu %s nicht ladbar: %s", ref, exc)
            return None

    async def similar(self, track: Track, limit: int = 20) -> list[Track]:
        """Ähnliches aus derselben Quelle (B6); unbekannte Quelle -> leer."""
        src = self.sources.get(track.ref.source)
        if src is None:
            return []
        try:
            return await src.similar(track, limit)  # type: ignore[attr-defined]
        except MediaError as exc:
            log.info("Ähnliche zu %s fehlgeschlagen: %s", track.ref, exc)
            return []

    # ----------------------------------------------------- Auflösung (B1)
    async def resolve(self, query: str) -> Track:
        """Eingabe -> ein abspielbarer Track.

        Reihenfolge: direktes Verweis-Format (`yt:ID`, `jellyfin:ID`,
        `file:/pfad`, YouTube-URL) → Jellyfin-Suche (nur bei ausreichendem
        Match, sonst würde YouTube „Artist - Title“ verdeckt) → Cache →
        YouTube-Suche → Fehler.
        """
        query = (query or "").strip()
        if not query:
            raise MediaError("Leere Suchanfrage.")
        direct = await self._resolve_direct(query)
        if direct is not None:
            return direct
        if SourceKind.JELLYFIN in self.sources:
            try:
                hits = await self.sources[SourceKind.JELLYFIN].search(query, 5)  # type: ignore[attr-defined]
            except MediaError as exc:
                log.info("Jellyfin-Suche bei %r fehlgeschlagen: %s", query, exc)
                hits = []
            best = max(hits,
                       key=lambda t: match_score(query, t.title, t.artist),
                       default=None)
            if best is not None and match_score(query, best.title, best.artist) \
                    >= self.settings.jellyfin_min_score:
                return best
        if self.youtube is not None and self.youtube.cache is not None:
            hit = await asyncio.to_thread(self._cache_lookup, query)
            if hit is not None:
                return hit
        if self.youtube is not None:
            hits = await self.youtube.search(query, 5)
            if hits:
                best_yt = max(hits, key=lambda t: float(t.extra.get("score", 0.0)))
                if float(best_yt.extra.get("score", 0.0)) > 0.0:
                    return best_yt
        raise MediaError(f"Nichts gefunden: {query}")

    def _cache_lookup(self, query: str):
        """Cache-Treffer als Track (library.cache.CacheIndex.search)."""
        cache = self.youtube.cache if self.youtube else None
        search = getattr(cache, "search", None)
        if search is None:
            return None
        hits = search(query, 5)
        return hits[0] if hits else None

    async def _resolve_direct(self, query: str) -> Track | None:
        """Verweis-Formate und lokale Pfade ohne Suche auflösen.

        None = keine Verweis-Form (dann regulär suchen). Ein erkannter, aber
        nicht auflösbarer Verweis (``yt:unbekannt``, tote YouTube-URL) wirft
        ``MediaError`` – ``resolve`` garantiert sonst einen Track zurück.
        """
        lowered = query.lower()
        vid = find_video_id(query)
        if vid and ("youtube" in lowered or "youtu.be" in lowered):
            return await self._require(TrackRef(SourceKind.YOUTUBE, vid))
        for prefix, kind in (("yt:", SourceKind.YOUTUBE),
                             ("youtube:", SourceKind.YOUTUBE),
                             ("jellyfin:", SourceKind.JELLYFIN),
                             ("file:", SourceKind.FILE)):
            if lowered.startswith(prefix):
                ident = query[len(prefix):].strip()
                if not ident:
                    return None
                ref = TrackRef(kind, ident)
                if kind is SourceKind.FILE:
                    return self._file_track_checked(ident)
                return await self._require(ref)
        if lowered.startswith(("http://", "https://")):
            if vid:
                return await self._require(TrackRef(SourceKind.YOUTUBE, vid))
            raise MediaError("Diese URL kenne ich nicht – bitte YouTube-Link.")
        if query.startswith("/") or lowered.startswith(("\\\\", "drive:")):
            return self._file_track_checked(query)
        return None

    def _file_track_checked(self, path: str) -> Track:
        """Lokale Datei nur unter den freigegebenen Wurzeln der Dateiquelle (Review-Fund 10).
        Ohne Dateiquelle gibt es keine – sie koennte ohnehin nicht abgespielt werden."""
        src = self.sources.get(SourceKind.FILE)
        if not isinstance(src, FileSource) or not src.allowed(path):
            raise MediaError("Datei liegt nicht in einem freigegebenen Ordner (file_roots).")
        track = self._file_track(path)
        if track is None:
            raise MediaError(f"Nichts gefunden: {path}")
        return track

    async def _require(self, ref: TrackRef) -> Track:
        track = await self.get(ref)
        if track is None:
            raise MediaError(f"Verweis nicht aufloesbar: {ref}")
        return track

    async def _get_or_none(self, ref: TrackRef) -> Track | None:
        track = await self.get(ref)
        if track is None:
            log.info("Direktverweis %s nicht auflösbar.", ref)
        return track

    def _file_track(self, path: str) -> Track | None:
        path = os.path.abspath(path)
        if not os.path.isfile(path):
            return None
        src = self.sources.get(SourceKind.FILE)
        if isinstance(src, FileSource):
            return src._track_for(path)  # interne Helfer-Methode, gleicher Prozess
        stem = os.path.splitext(os.path.basename(path))[0]
        return Track(ref=TrackRef(SourceKind.FILE, path), title=stem)

    # ------------------------------------------- Materialisieren (C3)
    async def materialize(self, track: Track) -> Playable:
        """model.Materializer für die Engine: Stream/Pfad/Download, je nach
        Quelle; parallele YouTube-Downloads desselben Titels teilen sich
        denselben Lauf (Coalescing)."""
        src = self.sources.get(track.ref.source)
        if src is None:
            raise MediaError(f"Keine Quelle für {track.ref}")
        if track.ref.source is not SourceKind.YOUTUBE:
            return await src.materialize(track)  # type: ignore[attr-defined]
        key = str(track.ref)
        task = self._pending.get(key)
        if task is None or task.done():
            task = asyncio.create_task(self._download(track), name=f"yt-dl:{key}")
            task.add_done_callback(_consume_task_exception)
            self._pending[key] = task
        return await asyncio.shield(task)

    async def _download(self, track: Track) -> Playable:
        src = self.sources[SourceKind.YOUTUBE]
        ref = str(track.ref)
        try:
            cb = None
            if self.progress is not None:
                def cb(frac: float, _t: Track = track) -> None:
                    self._emit(_t, frac, "running", None)
            try:
                playable = await src.materialize(track, progress=cb)  # type: ignore[attr-defined]
            except Exception as exc:
                self._emit(track, 0.0, "error", str(exc))
                raise
            self._emit(track, 1.0, "done", None)
            return playable
        finally:
            self._pending.pop(ref, None)

    def _emit(self, track: Track, fraction: float, state: str,
              error: str | None) -> None:
        """Download-Fortschritt an den Injektor, ohne ihn sterben zu lassen."""
        if self.progress is None:
            return
        try:
            if self._legacy_progress:
                self.progress(track, fraction)  # type: ignore[misc]
            else:
                self.progress(str(track.ref), fraction, state, error)
        except Exception:  # noqa: BLE001
            log.debug("Fortschritts-Callback fehlgeschlagen", exc_info=True)

    async def __call__(self, track: Track) -> Playable:
        """Direkter Aufruf wie ``model.Materializer`` verlangt."""
        return await self.materialize(track)


def _consume_task_exception(task: asyncio.Task) -> None:
    """Coalescing-Läufer: Fehler werden erst beim Wartenden geworfen; hier nur
    das „exception never retrieved“-Rauschen vermeiden."""
    if not task.cancelled() and task.exception() is not None:
        log.debug("Download-Lauf fehlgeschlagen: %s", task.exception())
