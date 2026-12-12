"""Lokale Dateien als Musikquelle (WP2, Plan-B-Lücke „eigene Dateien“).

Über Suchbegriff + erlaubte Wurzeln wird das Dateisystem durchsucht; die
Treffer spielen wir direkt ab (kein Transcoding – der Client bzw
FFmpeg/libmpv kann das). Metadaten lesen wir sparsam: Datei-Eigenschaften
für Größe/Mtime, Dauer/Loudness nur wenn Mutagen verfügbar ist – es ist ein
yt-dlp-Abhängigkeit, aber das hier bleibt optional toleriert.
"""

from __future__ import annotations

import asyncio
import logging
import os
from dataclasses import dataclass
from typing import Iterable

from ..model import MediaError, Playable, SourceKind, Track, TrackRef
from .match import match_score

log = logging.getLogger(__name__)

#: Endungen, die wir als Musikdateien akzeptieren (kleinbuchstabiert).
DEFAULT_EXTENSIONS = (".mp3", ".m4a", ".aac", ".opus", ".ogg", ".oga",
                      ".flac", ".wav", ".wma", ".mka", ".mkv", ".mp4")


@dataclass(slots=True)
class FileSourceSettings:
    """Wurzeln und Filter mit Defaults; die Liste kommt von WP5 (Env/Config)."""
    roots: tuple[str, ...] = ()         # durchsuchte und freigegebene Verzeichnisse
    # Zusaetzlich lesbare Ordner (nicht durchsucht), z.B. das Cache-Verzeichnis. Dateien
    # ausserhalb von roots + extra_allowed liefert die Quelle nie (kein Lesen beliebiger Pfade
    # ueber /play oder /artwork).
    extra_allowed: tuple[str, ...] = ()
    extensions: tuple[str, ...] = DEFAULT_EXTENSIONS
    max_depth: int = 6                  # Abbruch nach dieser Verzeichnistiefe
    max_files: int = 20000              # Schutz gegen zu große Bäume


class FileSource:
    """``djqwen.model.Source`` für lokale Audiodateien. Zustandslos außer den
    Settings; die Suche läuft blockierend im Thread, damit der Loop frei bleibt."""

    kind = SourceKind.FILE

    def __init__(self, settings: FileSourceSettings | None = None) -> None:
        self.settings = settings or FileSourceSettings()

    async def available(self) -> bool:
        return any(os.path.isdir(r) for r in self.settings.roots)

    def allowed(self, path: str) -> bool:
        """Liegt ``path`` (nach Aufloesen von Symlinks/``..``) unter einer freigegebenen Wurzel?"""
        return path_within(path, (*self.settings.roots, *self.settings.extra_allowed))

    # -------------------------------------------------------------- Suche
    def _walk(self) -> Iterable[str]:
        exts = tuple(e.lower() for e in self.settings.extensions)
        count = 0
        for root in self.settings.roots:
            if not os.path.isdir(root):
                continue
            base_depth = os.path.abspath(root).rstrip(os.sep).count(os.sep)
            for dirpath, dirnames, filenames in os.walk(root):
                depth = os.path.abspath(dirpath).count(os.sep) - base_depth
                if depth >= self.settings.max_depth:
                    dirnames[:] = []
                dirnames[:] = [d for d in dirnames if not d.startswith(".")]
                for name in filenames:
                    if name.startswith("."):
                        continue
                    if not name.lower().endswith(exts):
                        continue
                    count += 1
                    if count > self.settings.max_files:
                        log.warning("Dateiquelle: Datei-Limit %d erreicht",
                                    self.settings.max_files)
                        return
                    yield os.path.join(dirpath, name)

    def _scan_sync(self, query: str, limit: int) -> list[Track]:
        words = _query_words(query)
        scored: list[tuple[float, str]] = []
        for path in self._walk():
            if not words:
                scored.append((1.0, path))
                continue
            stem = os.path.splitext(os.path.basename(path))[0]
            s = match_score(query, stem)
            if s > 0.0:
                scored.append((s, path))
        scored.sort(key=lambda item: (-item[0], item[1].lower()))
        out: list[Track] = []
        for score, path in scored[:max(1, limit)]:
            track = self._track_for(path)
            track.extra["score"] = score
            out.append(track)
        return out

    async def search(self, query: str, limit: int = 20) -> list[Track]:
        return await asyncio.to_thread(self._scan_sync, (query or "").strip(), limit)

    async def get(self, ref: TrackRef) -> Track | None:
        if ref.source is not SourceKind.FILE:
            return None
        path = _decode_path(ref.id)
        if not path or not self.allowed(path) or not os.path.isfile(path):
            return None
        return await asyncio.to_thread(self._track_for, path)

    async def similar(self, track: Track, limit: int = 20) -> list[Track]:
        """Titel desselben Interpreten – gleiche Idee wie Jellyfin-Instant-Mix,
        nur mit dem, was die Dateinamen/Metadaten hergeben."""
        if track.ref.source is not SourceKind.FILE:
            return []
        artist = (track.artist or "").strip()
        if not artist:
            return []
        out = await self.search(artist, limit + 1)
        return [t for t in out if t.ref != track.ref][:limit]

    # ------------------------------------------------------------ Abruf
    def _track_for(self, path: str) -> Track:
        stem = os.path.splitext(os.path.basename(path))[0]
        title, artist = _split(stem)
        duration = 0.0
        loudness: float | None = None
        music = {}
        try:
            import mutagen  # typischerweise dank yt-dlp vorhanden
            from mutagen.easyid3 import EasyID3  # noqa: F401
            tags = mutagen.File(path)
            if tags is not None:
                duration = float(getattr(tags.info, "length", 0) or 0)
                artist = str(_first_tag(tags, "artist", "albumartist")) or artist
                title = str(_first_tag(tags, "title")) or title
                loudness = _read_replaygain(tags)
                for key, names in (("bpm", ("bpm", "TBPM", "tmpo")),
                                   ("key", ("initialkey", "TKEY", "INITIALKEY")),
                                   ("energy", ("energy", "TXXX:ENERGY"))):
                    value = _first_tag(tags, *names)
                    if value:
                        music[key] = value
        except Exception:  # noqa: BLE001
            log.debug("Metadaten zu %s nicht lesbar", path, exc_info=True)
        try:
            stat = os.stat(path)
            size = stat.st_size
            mtime = stat.st_mtime
        except OSError:
            size, mtime = 0, 0.0
        return Track(
            ref=TrackRef(SourceKind.FILE, os.path.abspath(path)),
            title=title or stem, artist=artist,
            duration=duration, loudness_lufs=loudness,
            extra={**music, "path": os.path.abspath(path),
                   "ext": os.path.splitext(path)[1].lower(),
                   "size": size, "mtime": mtime},
        )

    async def materialize(self, track: Track) -> Playable:
        if track.ref.source is not SourceKind.FILE:
            raise MediaError(f"Kein lokaler Titel: {track.ref}")
        path = str(track.extra.get("path") or _decode_path(track.ref.id))
        if not path or not self.allowed(path):
            raise MediaError("Datei liegt nicht in einem freigegebenen Ordner (file_roots).")
        if not os.path.isfile(path):
            raise MediaError(f"Datei nicht gefunden: {path}")
        return Playable(track=track, location=os.path.realpath(path), is_local=True)


# ------------------------------------------------------------------ Helfer
def path_within(path: str, roots: Iterable[str]) -> bool:
    """True, wenn ``path`` real (Symlinks/``..`` aufgeloest) unter einer der ``roots`` liegt."""
    if not path:
        return False
    try:
        real = os.path.realpath(os.path.expanduser(path))
    except (OSError, ValueError):
        return False
    for root in roots:
        if not root:
            continue
        try:
            base = os.path.realpath(os.path.expanduser(root))
            if os.path.commonpath([real, base]) == base:
                return True
        except (OSError, ValueError):     # verschiedene Laufwerke o.ae.
            continue
    return False


def _query_words(query: str) -> list[str]:
    return [w for w in (query or "").lower().replace(",", " ").split() if w]


def _split(stem: str) -> tuple[str, str]:
    """„Artist - Titel“ trennen, sonst (leerer Interpret, ganzer Name)."""
    parts = stem.split(" - ", 1)
    if len(parts) == 2 and 0 < len(parts[0]) <= 60:
        return parts[1].strip(), parts[0].strip()
    return stem.strip(), ""


def _decode_path(ref_id: str) -> str:
    """Referenz-Id zurück in einen Pfad wandeln (lokal sind Id == Pfad)."""
    return (ref_id or "").strip()


def _first_tag(tags, *keys: str) -> str:
    for key in keys:
        try:
            value = tags.get(key)
        except Exception:  # noqa: BLE001
            value = None
        if isinstance(value, (list, tuple)) and value:
            return str(value[0])
        if value:
            return str(value)
    return ""


#: ReplayGain 2.0 normalisiert auf -18 LUFS; R128_TRACK_GAIN (Opus, RFC 7845) auf -23 LUFS.
RG2_REFERENCE_LUFS = -18.0
R128_REFERENCE_LUFS = -23.0


def _read_replaygain(tags) -> float | None:
    """Track-Gain-Tag -> gemessene Lautheit (LUFS): ``gemessen = referenz - gain``.

    ``REPLAYGAIN_TRACK_GAIN`` ("-6.5 dB", Referenz -18 LUFS; bei ID3 als
    ``TXXX:REPLAYGAIN_TRACK_GAIN``) und ``R128_TRACK_GAIN`` (Opus: Q7.8-Festkomma,
    Wert/256 dB, Referenz -23 LUFS)."""
    lufs: float | None = None
    raw = _first_tag(tags, "replaygain_track_gain", "REPLAYGAIN_TRACK_GAIN",
                     "TXXX:REPLAYGAIN_TRACK_GAIN", "TXXX:replaygain_track_gain")
    if raw:
        try:
            lufs = RG2_REFERENCE_LUFS - float(raw.strip().split()[0])
        except (ValueError, IndexError):
            lufs = None
    else:
        raw = _first_tag(tags, "R128_TRACK_GAIN", "r128_track_gain")
        if raw:
            try:
                lufs = R128_REFERENCE_LUFS - int(raw.strip()) / 256.0
            except ValueError:
                lufs = None
    if lufs is None:
        return None
    return lufs if -60.0 < lufs < -1.0 else None
