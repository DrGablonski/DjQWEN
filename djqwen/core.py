"""Kern-Assembly (M1): die einzige Stelle, die alle Bausteine verdrahtet.

Core baut auf: store, cache, resolver, hub, player (mit Datei-Hook `fetch`),
jellyfin (nur wenn konfiguriert) und LocalOutput – letzteres wird erst in
``start()`` geoeffnet. Dazu kommen JSON-faehiger Status, das Verteilen von
Player-Ereignissen an Zuhörer (API-WebSocket, spaeter Menüleiste) und die
Spiel-Kommandos des Dashboards.
"""

from __future__ import annotations

import asyncio
import dataclasses
import io
import logging
import os
import re
from typing import Awaitable, Callable

import av

from .audio_out import LocalOutput
from .cache import SongCache
from .config import Config
from .hub import Hub, Sink
from .jellyfin import JellyfinClient
from .player import Player
from .store import Track, TrackStore
from .ytdl import MediaError, MediaResolver, Resolved

log = logging.getLogger(__name__)

Listener = Callable[[str, dict], Awaitable[None]]

# Direkte Schluessel-Eingabe im Dashboard: `yt:VIDEO_ID` bzw. `youtube:VIDEO_ID`.
_DIRECT_KEY = re.compile(r"^(yt|youtube):\s*(\S+)$", re.IGNORECASE)


def _direct_resolved(query: str) -> Resolved | None:
    """`yt:ID` ohne Suche als festen Treffer bauen; sonst None."""
    m = _DIRECT_KEY.match(query.strip())
    if not m:
        return None
    vid = m.group(2)
    return Resolved(key=f"youtube:{vid}", title=vid, uploader="",
                    url=f"https://www.youtube.com/watch?v={vid}", duration=0.0)


def _frame_to_jpeg(frame: av.VideoFrame, quality: int = 85) -> bytes:
    """Bild als JPEG-Bytes (im Worker-Thread, siehe Core._baer_jpeg_loop)."""
    buf = io.BytesIO()
    frame.to_image().save(buf, "JPEG", quality=quality)
    return buf.getvalue()


class Core:
    def __init__(self, cfg: Config) -> None:
        cfg.ensure_dirs()
        self.cfg = cfg
        self.store = TrackStore(cfg.db_path, cfg.tmp_dir)
        self.cache = SongCache(cfg.cache_dir, cfg.cache_max_mb)
        # Der Resolver nutzt das yt_dlp-Pythonmodul (kein Programm-Pfad noetig) und
        # schreibt Downloads direkt in diesen Cache.
        self.resolver = MediaResolver(cfg, self.cache)
        self.hub = Hub()
        self.jellyfin = JellyfinClient(cfg) if cfg.jellyfin_available else None
        self.jellyfin_ok = False
        self.output = LocalOutput(self.hub, cfg)  # start() erst in start()
        self.audio_ok = False
        self.player = Player(cfg, self.hub, self.store,
                             on_event=self._on_player_event, fetch=self._fetch)
        self._listeners: list[Listener] = []
        self._sweep_task: asyncio.Task | None = None
        # Eigener Hub-Sink nur fuer die Baer-Buehne der App: letzte Frame als
        # JPEG vorhalten (GET /baer.jpg); die Swift-App zieht im ~70-ms-Takt.
        self._baer_sink: Sink | None = None
        self._baer_jpeg: bytes | None = None
        self._baer_jpeg_task: asyncio.Task | None = None

    # ----------------------------------------------------------- Datei-Hook
    async def _fetch(self, track: Track, quiet: bool = False) -> None:
        """Spielfertige Datei zum Titel beschaffen (Hook fuer Player.play/prefetch).

        Reihenfolge: bekannte Datei -> lokaler Pfad im Schluessel -> Dauer-Cache
        -> Download ueber den Resolver (landet selbsttaetig im Cache, ytdL.download
        ruft cache.add). `quiet` kommt nur vom Vorladen; der Weg ist derselbe.
        Fehler werden grundschaetzlich als MediaError weitergereicht, damit der
        Player sauber „missing“ melden kann."""
        if track.playable:
            return
        if os.sep in track.key and os.path.exists(track.key):
            track.abs_path = os.path.abspath(track.key)
            return
        hit = self.cache.lookup(track.key)
        if hit:
            self.cache.touch(track.key)
            track.abs_path = hit
            return
        if ":" not in track.key:
            raise MediaError(f"Weder Datei noch Quelle bekannt fuer {track.key!r}.")
        resolved = Resolved(key=track.key, title=track.title, url=track.url,
                            duration=track.duration, uploader=track.uploader)
        try:
            # M1 reicht Audio; Video-Qualitaet wird spaeter wählbar (C7).
            track.abs_path = await self.resolver.download_async(
                resolved, want_video=False, dest_dir=self.cfg.tmp_dir)
        except MediaError:
            raise
        except Exception as exc:  # noqa: BLE001
            raise MediaError(f"Download von {track.key!r} fehlgeschlagen: {exc}") from exc

    # --------------------------------------------------------- Start/Stop
    async def start(self, *, skip_audio: bool = False) -> None:
        """Audioausgabe oeffnen (fehlendes Geraet ist kein Abbruch), Jellyfin
        antesten, Cache-Aufräumung im Worker-Thread starten."""
        if not skip_audio:
            try:
                self.output.start()
                self.audio_ok = True
            except RuntimeError as exc:
                self.audio_ok = False
                log.warning("Kein Audio-Geraet: %s", exc)
        if self.jellyfin is not None:
            try:
                self.jellyfin_ok = await self.jellyfin.available()
            except Exception:  # noqa: BLE001 – ohne Jellyfin laeuft alles weiter
                self.jellyfin_ok = False
        if self._sweep_task is None:
            self._sweep_task = asyncio.create_task(asyncio.to_thread(self.cache.sweep_orphans))
        # Eigenen Video-Sink anhangen und regelmaessig leeren ("latest wins").
        if self._baer_sink is None:
            self._baer_sink = self.hub.new_sink()
        if self._baer_jpeg_task is None:
            self._baer_jpeg_task = asyncio.create_task(self._baer_jpeg_loop())

    async def _baer_jpeg_loop(self) -> None:
        """Video-Puffer des eigenen Sinks leeren, letzte Frame als JPEG cachen.

        Die Bildkonvertierung (av -> PIL -> JPEG) laeuft im Worker-Thread;
        ein ~125-ms-Rhythmus reicht fuer die 70-ms-Abfrage der App allemal."""
        sink = self._baer_sink
        assert sink is not None
        log.info("Baer-JPEG-Loop laeuft")
        while True:
            frame: av.VideoFrame | None = None
            while True:
                nxt = sink.take_video()
                if nxt is None:
                    break
                frame = nxt
            sink.audio.clear()
            if frame is not None:
                try:
                    self._baer_jpeg = await asyncio.to_thread(_frame_to_jpeg, frame)
                except Exception:  # noqa: BLE001 – Umbau defekt: altes Bild stehen lassen
                    log.warning("Baer-JPEG-Werdung fehlgeschlagen", exc_info=True)
            await asyncio.sleep(0.125)

    async def stop(self) -> None:
        """Alles in Ruhe schliessen: Mix-Loop, Ausgabe, Jellyfin, Datenbanken."""
        if self._sweep_task is not None:
            await asyncio.gather(self._sweep_task, return_exceptions=True)
            self._sweep_task = None
        if self._baer_jpeg_task is not None:
            self._baer_jpeg_task.cancel()
            await asyncio.gather(self._baer_jpeg_task, return_exceptions=True)
            self._baer_jpeg_task = None
        if self._baer_sink is not None:
            self.hub.drop_sink(self._baer_sink)
            self._baer_sink = None
        await self.player.shutdown()
        self.output.stop()
        if self.jellyfin is not None:
            await self.jellyfin.close()
        self.store.close()
        self.cache.close()

    # --------------------------------------------------------------- Status
    def status(self) -> dict:
        """JSON-faehiger Gesamtzustand (API, WebSocket-Push, Dashboard)."""
        st = self.player.status()
        st["track"] = dataclasses.asdict(st["track"]) if st["track"] is not None else None
        st["audio_ok"] = self.audio_ok
        st["jellyfin"] = self.jellyfin_ok
        st["cache_bytes"] = self.cache.total_bytes()
        st["queue"] = [list(entry) for entry in st["queue"]]
        # Baer-Buehne: laeuft der tanzende Baer gerade? Und sein gemessenes Tempo.
        st["baer"] = False
        st["bpm"] = 0
        try:
            st["baer"] = bool(self.player._baer_active())
            if self.player.baer is not None:
                st["bpm"] = max(0, int(round(float(self.player.baer.clock.song_bpm or 0.0))))
        except Exception:  # noqa: BLE001 – Status darf nie an Nebendetails scheitern
            log.debug("Baer-Status nicht lesbar", exc_info=True)
        return st

    @property
    def baer_jpeg(self) -> bytes | None:
        """Letztes Baer-Bild als JPEG (fuer GET /baer.jpg), sonst None."""
        return self._baer_jpeg

    # ------------------------------------------------------- Ereignisse
    def add_listener(self, cb: Listener) -> None:
        self._listeners.append(cb)

    def remove_listener(self, cb: Listener) -> None:
        try:
            self._listeners.remove(cb)
        except ValueError:
            pass

    async def _on_player_event(self, typ: str, daten: dict) -> None:
        """Player-Ereignis JSON-faehig machen (Track -> dict) und verteilen."""
        data = dict(daten)
        if isinstance(data.get("track"), Track):
            data["track"] = dataclasses.asdict(data["track"])
        for cb in list(self._listeners):
            try:
                await cb(typ, data)
            except Exception:  # noqa: BLE001 – ein Zuhörer darf nie den Mix stoeren
                log.exception("Zuhörer fuer Ereignis %s fehlgeschlagen", typ)

    # ------------------------------------------------------------ Kommandos
    async def play_query(self, query: str, requester: str = "") -> Track:
        """Suchbegriff/Link (oder `yt:ID`) aufloesen und sofort abspielen."""
        resolved = _direct_resolved(query)
        if resolved is None:
            resolved = await self.resolver.resolve_async(query)
        track = self.store.note_request(resolved.key, title=resolved.title, url=resolved.url,
                                        duration=resolved.duration, uploader=resolved.uploader)
        await self.player.play(track, requester)
        return track

    async def play_key(self, key: str, requester: str = "") -> Track:
        track = self.store.get(key)
        if track is None:
            raise MediaError(f"Titel {key!r} ist nicht bekannt.")
        await self.player.play(track, requester)
        return track

    async def enqueue_key(self, key: str, requester: str = "") -> Track:
        """Hinten anstellen; unbekannte `yt:`-Schluessel werden als Stub angelegt,
        damit spaeter der Download greift (normale Suchtreffer kennt der Store)."""
        track = self.store.get(key)
        if track is None:
            resolved = _direct_resolved(key)
            if resolved is not None:
                key = resolved.key          # `yt:ID` und Queue hoeren auf demselben Schluessel
                track = self.store.note_request(resolved.key, title=resolved.title,
                                                url=resolved.url, duration=resolved.duration,
                                                uploader=resolved.uploader)
            else:
                track = self.store.note_request(key)
        self.player.enqueue(track.key, requester)   # immer mit dem (normalisierten) Store-Schluessel
        return track
