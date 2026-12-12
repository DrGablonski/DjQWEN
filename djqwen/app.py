"""Core: baut alle Pakete zu einem lauffaehigen Kern zusammen (WP5).

    core = Core(Config.load())
    await core.start()
    ...                    # api/ ruft Core-Methoden, WS-Clients abonnieren core.bus
    await core.stop()

Verantwortung des Cores (alles, was zwischen den Paketen liegt):

- Ereignisfluss: Engine (Mixer-Thread) -> ``engine.*`` an den Controller, Rest thread-sicher
  auf den EventBus; Controller-Ereignisse werden angereichert (``state`` + health/bpm/cache).
- Beat-Takt (~8 Hz) aus dem ``BeatAnalyzer``-Tap, Health-Pruefung, Download-Fortschritt.
- Verlauf (Titelende/Skip), Jellyfin-Play-Reporting, Queue-Persistenz.
- ``PlayerCommands`` fuer den Assistant.

Nichts davon darf den Kern umwerfen: fehlt Jellyfin/LLM/Piper/Audio, steht es im Health-Status.
"""

from __future__ import annotations

import asyncio
import logging
import os
import shutil
import threading
import time
from dataclasses import dataclass
from typing import Any, Awaitable, Coroutine

import aiohttp

from djqwen.analysis.beat import BeatAnalyzer
from djqwen.audio.engine import Engine
from djqwen.audio.output import AudioOutput, NullOutput
from djqwen.config import RUNTIME_KEYS, Config
from djqwen.dj.assistant import Assistant
from djqwen.dj.llm import LlmClient
from djqwen.dj.moderator import Moderator
from djqwen.dj.radio import RadioProvider
from djqwen.dj.tts import PiperTts
from djqwen.events import EventBus
from djqwen.library.adapters import HistoryViewAdapter, StatsViewAdapter
from djqwen.library.cache import CacheIndex
from djqwen.library.db import Database
from djqwen.library.history import History
from djqwen.library.playlists import Playlists
from djqwen.library.stats import Stats
from djqwen.model import (Event, MediaError, PlayState, QueueItem, RepeatMode, SourceKind,
                          Track, TrackRef)
from djqwen.playback.controller import PlayerController
from djqwen.sources.files import FileSource
from djqwen.sources.jellyfin import JellyfinClient, JellyfinLibrary, JellyfinSource
from djqwen.sources.resolver import Resolver
from djqwen.sources.youtube import YouTubeSource

log = logging.getLogger(__name__)

QUEUE_STATE_VERSION = 1


class CoreError(Exception):
    """Nutzerlesbarer Fehler mit Code (die API macht daraus ``{"error","code"}``)."""

    def __init__(self, message: str, code: str = "error", status: int = 400) -> None:
        super().__init__(message)
        self.message = message
        self.code = code
        self.status = status


def _health(ok: bool | None, detail: str) -> dict[str, Any]:
    return {"ok": ok, "detail": detail}


@dataclass(slots=True)
class _NowPlaying:
    """Laufender Titel aus Sicht von Verlauf und Jellyfin-Reporting."""
    item: QueueItem
    started_at: float
    position: float = 0.0
    duration: float = 0.0
    last_report: float = 0.0


def youtube_health(cfg: Config) -> dict[str, Any]:
    if not cfg.youtube_enabled:
        return _health(None, "deaktiviert")
    missing = [name for name in ("ffmpeg", "ffprobe") if not shutil.which(name)]
    if missing:
        return _health(False, "Für Downloads fehlt " + ", ".join(missing) + ". Bitte FFmpeg installieren.")
    return _health(True, "FFmpeg und FFprobe verfügbar")


def queue_item_from_json(d: dict) -> QueueItem:
    return QueueItem(track=Track.from_json(d["track"]), id=str(d.get("id") or ""),
                     origin=str(d.get("origin") or "user"),
                     added_at=float(d.get("added_at") or time.time()))


class Core:
    def __init__(self, config: Config, *, output: AudioOutput | None = None,
                 no_audio: bool = False, persist_queue: bool = True) -> None:
        self.config = config
        self.persist_queue = persist_queue
        self.no_audio = no_audio
        self._output_override = output
        self.bus = EventBus()
        self.started = False
        self.loop: asyncio.AbstractEventLoop | None = None
        self._loop_thread: int | None = None
        # Komponenten (in start() gebaut)
        self.db: Database | None = None
        self.cache: CacheIndex | None = None
        self.history: History | None = None
        self.stats: Stats | None = None
        self.playlists: Playlists | None = None
        self.jellyfin_client: JellyfinClient | None = None
        self.jellyfin: JellyfinSource | None = None
        self.jellyfin_library: JellyfinLibrary | None = None
        self.youtube: YouTubeSource | None = None
        self.files: FileSource | None = None
        self.resolver: Resolver | None = None
        self.llm: LlmClient | None = None
        self.tts: PiperTts | None = None
        self.moderator: Moderator | None = None
        self.radio: RadioProvider | None = None
        self.assistant: Assistant | None = None
        self.commands: CoreCommands | None = None
        self.beat: BeatAnalyzer | None = None
        self.engine: Engine | None = None
        self.controller: PlayerController | None = None
        self.http: aiohttp.ClientSession | None = None
        # Laufzeit
        self.health: dict[str, dict[str, Any]] = {
            "audio": _health(None, "startet"), "jellyfin": _health(None, "startet"),
            "llm": _health(None, "startet"), "tts": _health(None, "startet"),
            "youtube": _health(None, "startet")}
        self._bpm: float | None = None
        self._cache_bytes = 0
        self._tasks: set[asyncio.Task] = set()
        self._detached: set[asyncio.Task] = set()
        self._loops: list[asyncio.Task] = []
        self._now: _NowPlaying | None = None
        self._cut_item: str | None = None          # vom Nutzer abgebrochener Eintrag (Skip)
        self._save_handle: asyncio.TimerHandle | None = None
        self._sleep_task: asyncio.Task | None = None
        self._dl_lock = threading.Lock()
        self._dl_last: dict[str, tuple[float, float]] = {}
        self._llm_checked = 0.0
        self._last_beat_state = False

    # ================================================================ Lebenszyklus
    async def start(self) -> None:
        if self.started:
            return
        cfg = self.config
        self.loop = asyncio.get_running_loop()
        self._loop_thread = threading.get_ident()
        self.bus.bind(self.loop)
        cfg.ensure_dirs()

        # Bibliothek
        self.db = Database(cfg.db_path)
        try:
            cfg.apply_runtime(self.db.all_settings())
        except Exception:  # noqa: BLE001
            log.exception("Laufzeit-Einstellungen nicht lesbar")
        self.cache = CacheIndex(self.db, cfg.cache_settings())
        self.history = History(self.db)
        self.stats = Stats(self.db)
        self.playlists = Playlists(self.db)
        history_view = HistoryViewAdapter(self.history, self.db)
        stats_view = StatsViewAdapter(self.db)
        self._cache_bytes = self.cache.total_bytes()

        # Quellen
        if cfg.has_jellyfin:
            self.jellyfin_client = JellyfinClient(cfg.jellyfin_settings())
            self.jellyfin = JellyfinSource(self.jellyfin_client)
            self.jellyfin_library = JellyfinLibrary(self.jellyfin_client)
        if cfg.youtube_enabled:
            yts = cfg.youtube_settings()
            yts.tmp_dir = ""          # eigenes Tmp je Download (wird nach Cache-Uebernahme geloescht)
            self.youtube = YouTubeSource(yts, cache=self.cache)
        self.files = FileSource(cfg.file_settings())
        self.resolver = Resolver(jellyfin=self.jellyfin, youtube=self.youtube, files=self.files,
                                 settings=cfg.resolver_settings(), progress=self._on_download)

        # DJ-Gehirn
        profiles = cfg.llm_profiles_list()
        self.llm = LlmClient(profiles, cfg.llm_settings()) if profiles else None
        self.tts = PiperTts(cfg.tts_settings())
        self.moderator = Moderator(llm=self.llm, tts=self.tts, settings=cfg.moderator_settings())
        self.radio = RadioProvider(similar=self.resolver.similar, search=self.search_flat,
                                   history=history_view, stats=stats_view, llm=self.llm,
                                   settings=cfg.radio_settings())
        self.commands = CoreCommands(self)
        self.assistant = Assistant(commands=self.commands, search=self.search_flat,
                                   history=history_view, llm=self.llm, radio=self.radio,
                                   settings=cfg.assistant_settings())

        # Audio
        self.beat = BeatAnalyzer()
        output = self._output_override
        if output is None:
            output = NullOutput(speed=1.0) if self.no_audio else self._sound_output()
        self.engine = Engine(cfg.engine_settings(), output, self._engine_sink, tap=self.beat)
        narrator = self.moderator if cfg.moderation_enabled else None
        provider = RadioWithFallback(self.radio, history_view, self.jellyfin_library)
        self.controller = PlayerController(self.engine, self.resolver, narrator, provider,
                                           self._controller_sink, cfg.controller_settings())
        self.controller.context_provider = self._narration_context
        await self.controller.start()
        await asyncio.to_thread(self.engine.start)

        self.http = aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=20, connect=5))
        if self.persist_queue:
            self._restore_queue()
        self._update_static_health()
        self._loops = [
            self.loop.create_task(self._health_loop(), name="djqwen-health"),
            self.loop.create_task(self._beat_loop(), name="djqwen-beat"),
        ]
        self.started = True
        log.info("Kern gestartet (Daten: %s, Audio: %s)", cfg.data_dir,
                 "aus" if self.no_audio else "an")

    def _sound_output(self) -> AudioOutput:
        try:
            from djqwen.audio.output import SoundDeviceOutput
        except Exception as exc:  # noqa: BLE001
            log.warning("sounddevice nicht ladbar (%s) – ohne Ton", exc)
            out = NullOutput(speed=1.0)
            out.ok = False
            return out
        dev: int | str | None = self.config.audio_device or None
        if isinstance(dev, str) and dev.isdigit():
            dev = int(dev)
        return SoundDeviceOutput(dev)

    async def stop(self) -> None:
        if not self.started:
            return
        self.started = False
        if self.youtube is not None:
            # laufende yt-dlp-Downloads abbrechen – sonst wartet das Beenden auf sie
            self.youtube.abort_downloads()
        for t in self._loops:
            t.cancel()
        if self._sleep_task is not None:
            self._sleep_task.cancel()
        if self._save_handle is not None:
            self._save_handle.cancel()
            self._save_handle = None
        # Zustand sichern, bevor der Controller ihn abbaut
        try:
            self._save_queue()
        except Exception:  # noqa: BLE001
            log.exception("Queue nicht gespeichert")
        if self._now is not None:
            now, self._now = self._now, None
            self._log_play(now, skipped=False)
            await self._report_jellyfin("stop", now, timeout=2.0)
        pending = [t for t in self._loops + list(self._tasks) if not t.done()]
        for t in pending:
            t.cancel()
        if pending:
            await asyncio.gather(*pending, return_exceptions=True)
        if self.controller is not None:
            await self.controller.close()
        if self.engine is not None:
            await asyncio.to_thread(self.engine.close)
        for closer in (self.jellyfin_client, self.llm, self.http):
            if closer is not None:
                try:
                    await closer.close()
                except Exception:  # noqa: BLE001
                    log.debug("Schliessen fehlgeschlagen", exc_info=True)
        self.bus.close()
        if self.db is not None:
            self.db.close()
        log.info("Kern beendet")

    # ================================================================ Ereignisse
    def _engine_sink(self, ev: Event) -> None:
        """EventSink der Engine – kommt aus dem Mixer-/Ausgabe-Thread."""
        if ev.type.startswith("engine."):
            ctl = self.controller
            if ctl is not None:
                ctl.handle_engine_event(ev)
            if ev.type == "engine.error" and ev.data.get("where") == "audio":
                loop = self.loop
                if loop is not None and not loop.is_closed():
                    try:
                        loop.call_soon_threadsafe(self._update_static_health)
                    except RuntimeError:
                        pass
            return
        self.bus.publish_threadsafe(ev)

    def _controller_sink(self, ev: Event) -> None:
        if self.loop is not None and threading.get_ident() != self._loop_thread:
            try:
                self.loop.call_soon_threadsafe(self._controller_sink, ev)
            except RuntimeError:
                pass
            return
        try:
            self._observe(ev)
        except Exception:  # noqa: BLE001
            log.exception("Beobachtung von %s fehlgeschlagen", ev.type)
        if ev.type == "state":
            ev.data.update(self._extra_state())
        self.bus.publish(ev)

    def _extra_state(self) -> dict[str, Any]:
        return {"health": {k: dict(v) for k, v in self.health.items()},
                "bpm": self._bpm, "cache_bytes": self._cache_bytes}

    def emit(self, type_: str, **data: Any) -> None:
        self.bus.publish(Event(type_, data))

    def snapshot(self) -> dict[str, Any]:
        assert self.controller is not None
        snap = self.controller.snapshot()
        snap.update(self._extra_state())
        return snap

    # ---------------------------------------------------------------- Beobachter
    def _observe(self, ev: Event) -> None:
        t, d = ev.type, ev.data
        if t == "track":
            self._on_track(d)
        elif t == "position":
            now = self._now
            if now is not None:
                now.position = float(d.get("position") or 0.0)
                now.duration = float(d.get("duration") or now.duration)
                if (now.item.track.ref.source is SourceKind.JELLYFIN
                        and time.monotonic() - now.last_report >= 10.0):
                    now.last_report = time.monotonic()
                    self._spawn(self._report_jellyfin("progress", now))
        elif t == "state":
            if d.get("state") == PlayState.STOPPED.value and d.get("track") is None:
                self._finish_current()
            self._schedule_save()
        elif t == "queue":
            self._schedule_save()

    def _on_track(self, d: dict) -> None:
        ctl = self.controller
        item = ctl.current if ctl is not None else None
        if item is None or item.id != d.get("queue_item_id"):
            return
        if self._now is not None and self._now.item.id == item.id:
            return
        self._finish_current()
        self._now = _NowPlaying(item=item, started_at=time.time(), last_report=time.monotonic())
        try:
            assert self.db is not None
            self.db.save_track(item.track)
        except Exception:  # noqa: BLE001
            log.exception("Track nicht gespeichert")
        if item.track.ref.source is SourceKind.JELLYFIN:
            self._spawn(self._report_jellyfin("start", self._now))
        self._schedule_save()

    def _finish_current(self) -> None:
        now, self._now = self._now, None
        if now is None:
            return
        skipped = self._cut_item == now.item.id
        if skipped:
            self._cut_item = None
        if not skipped:
            # natuerliches Ende: ganzer Titel gilt als gehoert (Position laeuft nur 1 Hz/8 Hz)
            dur = now.duration or float(now.item.track.duration or 0.0)
            now.position = max(now.position, dur)
        self._log_play(now, skipped=skipped)
        if now.item.track.ref.source is SourceKind.JELLYFIN:
            self._spawn(self._report_jellyfin("stop", now))

    def _log_play(self, now: _NowPlaying, *, skipped: bool) -> None:
        if self.history is None:
            return
        try:
            self.history.log(now.item.track, seconds=now.position, skipped=skipped,
                             played_at=now.started_at)
        except Exception:  # noqa: BLE001
            log.exception("Verlauf nicht geschrieben")

    async def _report_jellyfin(self, what: str, now: _NowPlaying,
                               timeout: float = 10.0) -> None:
        lib = self.jellyfin_library
        if lib is None or now.item.track.ref.source is not SourceKind.JELLYFIN:
            return
        tid = now.item.track.ref.id
        pos_ms = int(now.position * 1000)
        try:
            if what == "start":
                coro = lib.report_start(tid, 0)
            elif what == "progress":
                coro = lib.report_progress(tid, pos_ms)
            else:
                coro = lib.report_stop(tid, pos_ms)
            await asyncio.wait_for(coro, timeout)
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001 – Reporting ist nie kritisch
            log.info("Jellyfin-Reporting (%s) fehlgeschlagen: %s", what, exc)

    # ---------------------------------------------------------------- Downloads
    def _on_download(self, ref: str, fraction: float, state: str,
                     error: str | None) -> None:
        """Resolver-Fortschritt (aus yt-dlp-Thread oder Loop) -> Event ``download``."""
        now = time.monotonic()
        with self._dl_lock:
            if state == "running":
                last = self._dl_last.get(ref)
                if last is not None and now - last[0] < 0.25 and fraction - last[1] < 0.05:
                    return
                self._dl_last[ref] = (now, fraction)
            else:
                self._dl_last.pop(ref, None)
        data: dict[str, Any] = {"ref": ref, "progress": round(float(fraction), 3), "state": state}
        if error:
            data["error"] = error
        self.bus.publish_threadsafe(Event("download", data))
        if state == "done" and self.loop is not None:
            try:
                self.loop.call_soon_threadsafe(self._spawn, self._after_download())
            except RuntimeError:
                pass

    async def _after_download(self) -> None:
        await self.prune_cache()

    async def prune_cache(self) -> None:
        cache = self.cache
        if cache is None:
            return
        await asyncio.to_thread(cache.prune)
        self._cache_bytes = await asyncio.to_thread(cache.total_bytes)

    async def refresh_cache_bytes(self) -> int:
        if self.cache is not None:
            self._cache_bytes = await asyncio.to_thread(self.cache.total_bytes)
        return self._cache_bytes

    # ---------------------------------------------------------------- Takte
    async def _beat_loop(self) -> None:
        interval = 1.0 / max(1.0, self.config.beat_hz)
        while True:
            await asyncio.sleep(interval)
            try:
                ctl, beat = self.controller, self.beat
                if ctl is None or beat is None:
                    continue
                if ctl.state != PlayState.PLAYING:
                    if self._last_beat_state:
                        self._last_beat_state = False
                    continue
                self._last_beat_state = True
                now = self._now
                if (now is not None and ctl.current is now.item and self.engine is not None
                        and self.engine.deck_id is not None):
                    now.position = max(now.position, self.engine.position)
                data = beat.event()
                self._bpm = data["bpm"] or None
                self.bus.publish(Event("beat", data))
            except Exception:  # noqa: BLE001
                log.exception("Beat-Takt")

    async def _health_loop(self) -> None:
        while True:
            try:
                await self.check_health()
            except asyncio.CancelledError:
                raise
            except Exception:  # noqa: BLE001
                log.exception("Health-Pruefung")
            await asyncio.sleep(max(1.0, self.config.health_interval))

    def _update_static_health(self) -> bool:
        new = dict(self.health)
        new["audio"] = self._audio_health()
        new["tts"] = self._tts_health()
        new["youtube"] = youtube_health(self.config)
        return self._set_health(new)

    def _audio_health(self) -> dict[str, Any]:
        eng = self.engine
        if self.no_audio:
            return _health(None, "aus (--no-audio)")
        if eng is None:
            return _health(None, "startet")
        if eng.audio_ok:
            return _health(True, "ok")
        return _health(False, eng.audio_error or "kein Audiogeraet")

    def _tts_health(self) -> dict[str, Any]:
        tts = self.tts
        voice = self.config.piper_voice
        if tts is not None and tts.available:
            if not self.config.moderation_enabled:
                return _health(None, "Moderation aus")
            return _health(True, os.path.basename(voice))
        if not voice:
            return _health(None, "keine Stimme konfiguriert")
        if not os.path.exists(voice):
            return _health(False, f"Stimme fehlt: {voice}")
        return _health(False, "Piper nicht gefunden")

    async def check_health(self, *, force_llm: bool = False) -> dict[str, dict[str, Any]]:
        new = dict(self.health)
        new["audio"] = self._audio_health()
        new["tts"] = self._tts_health()
        new["youtube"] = youtube_health(self.config)
        if self.jellyfin_client is None:
            new["jellyfin"] = _health(None, "nicht konfiguriert")
        else:
            try:
                info = await asyncio.wait_for(self.jellyfin_client.health(), 8.0)
                name = str(info.get("ServerName") or "Jellyfin")
                ver = str(info.get("Version") or "")
                new["jellyfin"] = _health(True, f"{name} {ver}".strip())
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # noqa: BLE001
                new["jellyfin"] = _health(False, str(exc) or exc.__class__.__name__)
        if self.llm is None:
            new["llm"] = _health(None, "nicht konfiguriert")
        else:
            due = time.monotonic() - self._llm_checked >= self.config.llm_health_interval
            if force_llm or due or self._llm_checked == 0.0:
                self._llm_checked = time.monotonic()
                try:
                    await asyncio.wait_for(self.llm.check(), self.config.llm_timeout + 5)
                except asyncio.CancelledError:
                    raise
                except Exception as exc:  # noqa: BLE001
                    new["llm"] = _health(False, str(exc) or "Zeitueberschreitung")
            h = self.llm.health
            if h.checked_at:
                new["llm"] = _health(bool(h.ok), h.detail or ("ok" if h.ok else "Fehler"))
        self._set_health(new)
        return self.health

    def _set_health(self, new: dict[str, dict[str, Any]]) -> bool:
        if new == self.health:
            return False
        self.health = new
        self.bus.publish(Event("health", {k: dict(v) for k, v in new.items()}))
        return True

    # ---------------------------------------------------------------- Queue-Persistenz
    def _schedule_save(self) -> None:
        if self.loop is None or not self.started or not self.persist_queue:
            return
        if self._save_handle is None:
            self._save_handle = self.loop.call_later(1.0, self._save_queue_cb)

    def _save_queue_cb(self) -> None:
        self._save_handle = None
        try:
            self._save_queue()
        except Exception:  # noqa: BLE001
            log.exception("Queue nicht gespeichert")

    def queue_state(self) -> dict[str, Any]:
        ctl = self.controller
        assert ctl is not None and self.engine is not None
        cur = ctl.current
        return {
            "version": QUEUE_STATE_VERSION,
            "current": cur.to_json() if cur is not None else None,
            "position": round(self._now.position, 1) if self._now is not None else 0.0,
            "upcoming": [it.to_json() for it in ctl.queue.upcoming],
            "shuffle": ctl.queue.shuffle,
            "repeat": ctl.queue.repeat.value,
            "dj_mode": ctl.dj_mode,
            "volume": round(self.engine.volume, 1),
        }

    def _save_queue(self) -> None:
        if self.db is None or self.controller is None or not self.persist_queue:
            return
        self.db.save_queue_state(self.queue_state())

    def _restore_queue(self) -> None:
        """Gespeicherte Queue zurueckholen – pausiert: nichts spielt, Play setzt fort."""
        assert self.db is not None and self.controller is not None and self.engine is not None
        try:
            state = self.db.load_queue_state()
        except Exception:  # noqa: BLE001
            log.exception("Queue-Zustand unlesbar")
            return
        if not state or state.get("version") != QUEUE_STATE_VERSION:
            return
        items: list[QueueItem] = []
        for raw in ([state.get("current")] if state.get("current") else []) + \
                list(state.get("upcoming") or []):
            try:
                items.append(queue_item_from_json(raw))
            except Exception:  # noqa: BLE001
                log.warning("Queue-Eintrag nicht wiederherstellbar – uebersprungen")
        ctl = self.controller
        ctl.queue.add_items(items)
        ctl.queue.set_shuffle(bool(state.get("shuffle")))
        try:
            ctl.queue.set_repeat(RepeatMode(state.get("repeat") or "off"))
        except ValueError:
            pass
        ctl.dj_mode = bool(state.get("dj_mode"))
        try:
            vol = float(state.get("volume", self.config.volume))
            self.engine.set_volume(vol)
        except (TypeError, ValueError):
            pass
        if items:
            log.info("Queue wiederhergestellt: %d Eintraege", len(items))

    # ================================================================ Aufgaben
    def _spawn(self, coro: Coroutine[Any, Any, Any] | Awaitable[Any], *,
               where: str = "core") -> asyncio.Task:
        task = asyncio.ensure_future(coro)
        self._tasks.add(task)

        def done(t: asyncio.Task) -> None:
            self._tasks.discard(t)
            detached = t in self._detached
            self._detached.discard(t)
            if t.cancelled():
                return
            exc = t.exception()
            if exc is None:
                return
            if isinstance(exc, (CoreError, MediaError)):
                log.info("%s: %s", where, exc)
                msg = str(exc)
            else:
                log.error("Hintergrundaufgabe (%s) fehlgeschlagen", where, exc_info=exc)
                msg = f"Interner Fehler: {exc}"
            if detached or where != "player":
                self.emit("error", message=msg, where=where)

        task.add_done_callback(done)
        return task

    async def run_command(self, coro: Coroutine[Any, Any, Any], *, wait: float = 0.3) -> Any:
        """Controller-Befehl starten; hoechstens ``wait`` s warten (Laden/Download laeuft weiter,
        Fortschritt kommt per Event). Fehler innerhalb der Wartezeit werden geworfen."""
        task = self._spawn(coro, where="player")
        done, _ = await asyncio.wait({task}, timeout=wait)
        if task in done:
            return task.result()
        self._detached.add(task)
        return None

    def _mark_cut(self) -> None:
        cur = self.controller.current if self.controller is not None else None
        self._cut_item = cur.id if cur is not None else None

    # ================================================================ Befehle (API)
    async def player_action(self, action: str) -> None:
        ctl = self.controller
        assert ctl is not None
        if action == "play":
            await self.run_command(ctl.resume())
        elif action == "pause":
            await ctl.pause()
        elif action == "toggle":
            await self.run_command(ctl.toggle())
        elif action in ("next", "previous", "stop"):
            before = ctl.current
            self._mark_cut()
            await self.run_command(getattr(ctl, action)())
            if action == "previous" and ctl.current is before:
                self._cut_item = None          # nur an den Titelanfang gesprungen
        else:
            raise CoreError(f"Unbekannte Aktion: {action}", "unknown_action", 404)

    async def seek(self, seconds: float) -> None:
        assert self.controller is not None
        await self.controller.seek(seconds)

    async def set_volume(self, percent: float) -> None:
        assert self.controller is not None
        await self.controller.set_volume(max(0.0, min(300.0, float(percent))))
        self._schedule_save()

    async def set_mode(self, *, shuffle: bool | None = None, repeat: str | None = None,
                       dj_mode: bool | None = None) -> None:
        ctl = self.controller
        assert ctl is not None
        if repeat is not None:
            try:
                mode = RepeatMode(repeat)
            except ValueError:
                raise CoreError("repeat muss off, one oder all sein", "bad_request") from None
            await ctl.set_repeat(mode)
        if shuffle is not None:
            await ctl.set_shuffle(bool(shuffle))
        if dj_mode is not None:
            await self.run_command(ctl.set_dj_mode(bool(dj_mode)))
        self._schedule_save()

    async def _narration_context(self, prev: Track | None, nxt: Track) -> dict[str, Any]:
        """Kontext fuer die Moderation: Stimmung des (noch) laufenden Titels aus dem
        BeatAnalyzer, Uhrzeit und wie lange der naechste Titel nicht lief."""
        ctx: dict[str, Any] = {"hour": time.localtime().tm_hour}
        if prev is not None and self.beat is not None:
            summary = self.beat.song_summary()
            if float(summary.get("seconds") or 0.0) >= 5.0:      # sonst nur Nullen
                ctx["mood"] = summary
        if self.history is not None:
            try:
                last = await asyncio.to_thread(self.history.last_played, str(nxt.ref))
            except Exception:  # noqa: BLE001
                log.debug("last_played fehlgeschlagen", exc_info=True)
                last = None
            if last is not None:
                ctx["next_days_since"] = max(0.0, (time.time() - last) / 86400.0)
        return ctx

    async def lookup_ref(self, ref: str) -> Track:
        """Ref-String -> Track: gespeicherte Metadaten, Cache, sonst die Quelle fragen."""
        try:
            tref = TrackRef.parse(ref)
        except ValueError:
            raise CoreError(f"Ungueltige Referenz: {ref}", "bad_ref") from None
        assert self.db is not None and self.resolver is not None and self.cache is not None
        track = await asyncio.to_thread(self.db.get_track, str(tref))
        if track is None:
            track = await asyncio.to_thread(self.cache.track_for_ref, str(tref))
        if track is None:
            try:
                track = await self.resolver.get(tref)
            except MediaError as exc:
                raise CoreError(str(exc), "not_found", 404) from None
        if track is None:
            raise CoreError(f"Titel nicht gefunden: {ref}", "not_found", 404)
        return track

    async def play(self, *, ref: str | None = None, query: str | None = None,
                   when: str = "now") -> QueueItem:
        if when not in ("now", "next", "end", "radio"):
            raise CoreError("when muss now, next, end oder radio sein", "bad_request")
        if ref:
            track = await self.lookup_ref(ref)
        elif query and query.strip():
            assert self.resolver is not None
            try:
                track = await self.resolver.resolve(query)
            except MediaError as exc:
                raise CoreError(str(exc), "not_found", 404) from None
        else:
            raise CoreError("ref oder query fehlt", "bad_request")
        return await self.play_track(track, when)

    async def play_track(self, track: Track, when: str = "now") -> QueueItem:
        ctl = self.controller
        assert ctl is not None and self.db is not None
        try:
            self.db.save_track(track)
        except Exception:  # noqa: BLE001
            log.exception("Track nicht gespeichert")
        if when in ("now", "radio"):
            self._mark_cut()
            coro = ctl.play_now(track, radio=when == "radio")
        elif when == "next":
            coro = ctl.play_next(track)
        else:
            coro = ctl.enqueue([track])
        result = await self.run_command(coro)
        if isinstance(result, QueueItem):
            return result
        if isinstance(result, list) and result:
            return result[0]
        item = self._find_item(track)
        if item is None:
            raise CoreError("Titel konnte nicht eingereiht werden", "play_failed", 500)
        return item

    def _find_item(self, track: Track) -> QueueItem | None:
        ctl = self.controller
        assert ctl is not None
        cands = ([ctl.current] if ctl.current is not None else []) + list(ctl.queue.upcoming) \
            + list(reversed(ctl.queue.history))
        return next((it for it in cands if it.track is track), None)

    # ---------------------------------------------------------------- Suche
    async def search(self, query: str, source: str = "all",
                     limit: int = 20, *, failed: list[str] | None = None) -> dict[str, list[Track]]:
        assert self.resolver is not None
        limit = max(1, min(100, int(limit)))
        if source == "all":
            res = await self.resolver.search_all(query, limit, failed=failed)
        else:
            try:
                kind = SourceKind(source)
            except ValueError:
                raise CoreError(f"Unbekannte Quelle: {source}", "bad_request") from None
            res = {kind.value: []}
            src = self.resolver.sources.get(kind)
            if src is not None and query.strip():
                try:
                    res[kind.value] = list(await src.search(query, limit))  # type: ignore[attr-defined]
                except MediaError as exc:
                    if failed is not None:
                        failed.append(source)
                    log.info("Suche in %s fehlgeschlagen: %s", source, exc)
                except Exception:  # noqa: BLE001
                    if failed is not None:
                        failed.append(source)
                    log.exception("Suche in %s fehlgeschlagen", source)
        res.setdefault("jellyfin", [])
        res.setdefault("youtube", [])
        if not self.config.file_roots:
            res.pop("file", None)
        tracks = [t for lst in res.values() for t in lst]
        if tracks:
            self._spawn(asyncio.to_thread(self._save_tracks, tracks))
        return res

    async def remember_collection(self, tracks: list[Track]) -> None:
        """Geladene Alben und Playlists beim Abspielen nicht erneut Titel fuer Titel abrufen."""
        try:
            await asyncio.to_thread(self._save_tracks, tracks)
        except Exception:  # noqa: BLE001
            log.exception("Sammlung konnte nicht lokal gespeichert werden")

    def _save_tracks(self, tracks: list[Track]) -> None:
        assert self.db is not None
        for t in tracks:
            self.db.save_track(t)

    async def search_flat(self, query: str, limit: int = 10) -> list[Track]:
        """``SearchFn`` fuer Radio/Assistant: Jellyfin vor Dateien vor YouTube."""
        res = await self.search(query, "all", limit)
        out: list[Track] = []
        for key in ("jellyfin", "file", "youtube"):
            out.extend(res.get(key) or [])
        return out[:limit]

    # ---------------------------------------------------------------- Queue
    async def edit_queue(self, action: str, values: list[str]) -> None:
        ctl = self.controller
        assert ctl is not None
        if action == "play":
            async def play_selected() -> None:
                item = ctl.queue.get(values[0])
                if item is None:
                    raise CoreError("Titel nicht mehr in der Warteschlange", "not_found", 404)
                self._mark_cut()
                await ctl.play_queued(item)

            await self.run_command(play_selected())
            return
        tracks = []
        if action in ("replace", "next", "end"):
            # Erst vollstaendig aufloesen, damit Fehler die alte Queue intakt lassen.
            for ref in values:
                tracks.append(await self.lookup_ref(ref))
            if action == "replace":
                self._mark_cut()
        try:
            if action in ("remove", "undo"):
                await ctl.edit_queue(action, values, tracks)
            else:
                await self.run_command(ctl.edit_queue(action, values, tracks))
        except ValueError as exc:
            raise CoreError(str(exc), "queue_changed", 409) from None

    async def queue_remove(self, item_id: str) -> None:
        assert self.controller is not None
        if not await self.controller.remove(item_id):
            raise CoreError("Eintrag nicht in der Warteschlange", "not_found", 404)

    async def queue_move(self, item_id: str, index: int) -> None:
        assert self.controller is not None
        if not await self.controller.move(item_id, int(index)):
            raise CoreError("Eintrag nicht in der Warteschlange", "not_found", 404)

    async def queue_clear(self) -> int:
        assert self.controller is not None
        n = len(self.controller.queue.upcoming)
        await self.controller.clear_queue()
        return n

    # ---------------------------------------------------------------- DJ
    async def ask(self, text: str) -> dict[str, Any]:
        assert self.assistant is not None
        result = await self.assistant.ask(text)
        reply = str(result.get("reply") or "")
        if reply:
            self.emit("dj_message", role="assistant", text=reply)
        return {"reply": reply, "actions": list(result.get("actions") or [])}

    def set_sleep_timer(self, minutes: float) -> None:
        if self._sleep_task is not None:
            self._sleep_task.cancel()
            self._sleep_task = None
        if minutes > 0:
            self._sleep_task = self._spawn(self._sleep_after(minutes * 60.0), where="sleep")

    async def _sleep_after(self, seconds: float) -> None:
        await asyncio.sleep(seconds)
        self._sleep_task = None
        if self.controller is not None:
            await self.controller.pause()

    # ---------------------------------------------------------------- Einstellungen
    def settings_dict(self) -> dict[str, Any]:
        return self.config.runtime_dict()

    async def patch_settings(self, changes: dict[str, Any]) -> dict[str, Any]:
        from djqwen.config import _coerce   # gleiche Typregeln wie die Config
        unknown = [k for k in changes if k not in RUNTIME_KEYS]
        if unknown:
            raise CoreError(f"Unbekannte Einstellung: {', '.join(unknown)}", "unknown_setting")
        clean: dict[str, Any] = {}
        for key, val in changes.items():
            try:
                clean[key] = _coerce(val, RUNTIME_KEYS[key])
            except (TypeError, ValueError):
                raise CoreError(f"Ungueltiger Wert fuer {key}", "bad_value") from None
        if clean.get("moderation_style", "normal") not in ("normal", "ruhig", "energisch", "kurz"):
            raise CoreError("Unbekannter Moderationsstil", "bad_value")
        if "moderation_every" in clean and clean["moderation_every"] < 1:
            raise CoreError("moderation_every muss >= 1 sein", "bad_value")
        if "crossfade_seconds" in clean and not 0 <= clean["crossfade_seconds"] <= 20:
            raise CoreError("crossfade_seconds muss zwischen 0 und 20 liegen", "bad_value")
        if "cache_limit_bytes" in clean and clean["cache_limit_bytes"] < 0:
            raise CoreError("cache_limit_bytes darf nicht negativ sein", "bad_value")
        assert self.db is not None
        for key, val in clean.items():
            setattr(self.config, key, val)
            await asyncio.to_thread(self.db.set_setting, key, val)
        self._apply_runtime()
        if "cache_limit_bytes" in clean:
            await self.prune_cache()
        return self.settings_dict()

    def _apply_runtime(self) -> None:
        cfg = self.config
        if self.engine is not None:
            self.engine.settings.crossfade = max(0.0, cfg.crossfade_seconds)
        if self.moderator is not None:
            self.moderator.settings.style = cfg.moderation_style
            self.moderator.settings.every_n_transitions = max(1, cfg.moderation_every)
        if self.controller is not None:
            self.controller.narrator = self.moderator if cfg.moderation_enabled else None
        if self.cache is not None:
            self.cache.settings.max_bytes = max(0, cfg.cache_limit_bytes)
        self._update_static_health()


class RadioWithFallback:
    """``NextTrackProvider`` um ``RadioProvider``: beim Kaltstart (keine Session-Historie,
    nichts laeuft) dient der gespeicherte Verlauf als Saat; findet das Radio gar nichts,
    kommen Zufallstitel aus Jellyfin – der DJ-Modus fuellt so auch eine leere Queue."""

    def __init__(self, radio: RadioProvider, history_view: HistoryViewAdapter,
                 library: JellyfinLibrary | None) -> None:
        self.radio = radio
        self.history_view = history_view
        self.library = library

    async def next_tracks(self, history: list[Track], current: Track | None,
                          n: int = 3) -> list[Track]:
        if not history and current is None:
            try:
                history = await asyncio.to_thread(self.history_view.recent, 30)
            except Exception:  # noqa: BLE001
                log.exception("Verlauf fuer DJ-Saat nicht lesbar")
        tracks = await self.radio.next_tracks(history, current, n)
        if tracks or self.library is None:
            return tracks
        avoid = {str(t.ref) for t in history[:30]}
        if current is not None:
            avoid.add(str(current.ref))
        try:
            pool = await self.library.random(max(n * 3, 10))
        except MediaError as exc:
            log.info("Jellyfin-Zufallstitel nicht ladbar: %s", exc)
            return []
        return [t for t in pool if str(t.ref) not in avoid][:n]


class CoreCommands:
    """``dj.protocols.PlayerCommands`` fuer den Assistant – ueber den Core verdrahtet."""

    def __init__(self, core: Core) -> None:
        self.core = core

    @property
    def _ctl(self) -> PlayerController:
        assert self.core.controller is not None
        return self.core.controller

    async def play(self, track: Track, when: str = "now") -> None:
        await self.core.play_track(track, when if when in ("now", "next", "end") else "now")

    async def create_playlist(self, name: str, tracks: list[Track]) -> None:
        playlists = self.core.playlists
        assert playlists is not None

        def save() -> None:
            info = playlists.create(name)
            try:
                for track in tracks:
                    playlists.add(info.id, str(track.ref), track)
            except Exception:
                playlists.delete(info.id)
                raise

        await asyncio.to_thread(save)

    async def queue_clear(self) -> int:
        return await self.core.queue_clear()

    async def skip(self) -> None:
        await self.core.player_action("next")

    async def previous(self) -> None:
        await self.core.player_action("previous")

    async def pause(self) -> None:
        await self._ctl.pause()

    async def resume(self) -> None:
        await self.core.player_action("play")

    async def toggle(self) -> None:
        await self.core.player_action("toggle")

    async def set_volume(self, percent: float) -> None:
        await self.core.set_volume(percent)

    async def volume_step(self, delta: float) -> None:
        assert self.core.engine is not None
        await self.core.set_volume(self.core.engine.volume + float(delta))

    async def set_dj_mode(self, on: bool) -> None:
        await self.core.set_mode(dj_mode=bool(on))

    async def now_playing(self) -> dict[str, Any] | None:
        snap = self.core.snapshot()
        if snap.get("track") is None:
            return None
        track = snap["track"]
        if self.core._bpm:
            track["extra"].setdefault("bpm", self.core._bpm)
        return {"track": track, "position": snap["position"],
                "duration": snap["duration"], "state": snap["state"]}

    async def history(self, limit: int = 10) -> list[Track]:
        core = self.core
        assert core.history is not None and core.db is not None
        view = HistoryViewAdapter(core.history, core.db)
        return await asyncio.to_thread(view.recent, int(limit))

    async def set_sleep_timer(self, minutes: float) -> None:
        self.core.set_sleep_timer(max(0.0, float(minutes)))
