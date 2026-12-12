"""PlayerController: Zustandsautomat, Queue, Vorladen, Narrator, DJ-Nachschub.

Laeuft komplett im asyncio-Loop. Die Engine meldet sich ueber ``handle_engine_event`` (thread-
sicher, WP5 verdrahtet ``engine.*``-Ereignisse dorthin); alle Engine-Aufrufe, die blockieren
koennen (``load``/``queue_next`` oeffnen das Medium), laufen per ``asyncio.to_thread``.

Ablauf eines Titelwechsels
--------------------------
1. Beginnt ein Titel, wird sofort der Nachfolger **materialisiert** (Download/Cache/Stream-URL).
2. Meldet die Engine ``engine.track_ending`` (Restzeit <= Crossfade + Vorlauf), wird der
   Nachfolger per ``engine.queue_next`` vorgemerkt und der **Narrator** angefragt
   (mit Timeout – die Ueberblendung wartet nie auf ihn).
3. Die Engine blendet selbststaendig ueber und meldet ``engine.track_started`` fuer das neue Deck;
   liegt dann eine Ansage bereit, wird sie per ``engine.say`` ueber die Ueberblendung gelegt.
4. Schlaegt das Materialisieren fehl: Event ``error``, Titel fliegt raus, naechster Kandidat.
"""

from __future__ import annotations

import asyncio
import logging
from dataclasses import dataclass, field
from typing import Any, Awaitable, Callable, Coroutine

from djqwen.audio.engine import Engine
from djqwen.redact import redact
from djqwen.model import (Event, EventSink, Materializer, Narrator, NextTrackProvider, PlayState,
                          Playable, QueueItem, RepeatMode, Track, VoiceClip)

from .queue import PlayQueue
from .transition import transition_seconds

log = logging.getLogger(__name__)


@dataclass(slots=True)
class ControllerSettings:
    """Einstellungen des PlayerControllers (WP5 baut sie aus Config/Env)."""
    narrator_timeout: float = 10.0       # so lange darf der Narrator hoechstens brauchen
    voice_latest: float = 12.0           # spaeter im neuen Titel wird keine Ansage mehr gelegt
    duck_db: float = -10.0
    narrate_on_start: bool = True        # auch beim Start aus dem Stopp ansagen
    skip_crossfade: float = 1.5          # next() mit vorgeladenem Nachfolger: kurze Ueberblendung
    skip_fade_in: float = 0.05           # next() ohne Vorladen: Einblenden des neuen Titels
    restart_threshold: float = 3.0       # previous(): spaeter als das -> an den Titelanfang
    skip_commit_wait: float = 2.0        # next(): so lange auf ein laufendes Vormerken warten
    pause_fade: float = 0.15
    resume_fade: float = 0.15
    stop_fade: float = 0.4
    dj_refill_below: int = 2             # DJ-Modus: Nachschub, wenn weniger kommende Titel
    dj_batch: int = 3
    dj_timeout: float = 30.0
    max_failures: int = 5                # so viele kaputte Titel in Folge, dann aufgeben
    position_interval: float = 1.0
    history_limit: int = 500


@dataclass(eq=False)
class _Prep:
    """Vorbereiteter Nachfolger."""
    item: QueueItem
    gen: int
    task: asyncio.Task | None = None
    playable: Playable | None = None
    deck: int | None = None              # in der Engine vorgemerkt
    committing: bool = False
    narr: asyncio.Task | None = None
    tasks: list[asyncio.Task] = field(default_factory=list)


class PlayerController:
    def __init__(self, engine: Engine, materializer: Materializer, narrator: Narrator | None,
                 next_provider: NextTrackProvider | None, events: EventSink,
                 settings: ControllerSettings | None = None) -> None:
        self.engine = engine
        self.materializer = materializer
        self.narrator = narrator
        self.next_provider = next_provider
        self._events = events
        self.settings = settings or ControllerSettings()
        self.queue = PlayQueue(history_limit=self.settings.history_limit)
        self.dj_mode = False
        self._radio_epoch = 0
        self._radio_requests: set[asyncio.Task] = set()
        self._undo: tuple[list[QueueItem], list[str]] | None = None
        self._state = PlayState.STOPPED
        self._current: QueueItem | None = None
        self._current_deck: int | None = None
        self._current_playable: Playable | None = None
        self._ending_seen = False
        self._decks: dict[int, QueueItem] = {}
        self._orphans: dict[int, list[Event]] = {}
        self._prep: _Prep | None = None
        self._gen = 0
        self._failures = 0
        self._loop: asyncio.AbstractEventLoop | None = None
        self._load_lock: asyncio.Lock | None = None
        self._tasks: set[asyncio.Task] = set()
        self._ticker: asyncio.Task | None = None
        self._refill: asyncio.Task | None = None
        self._clips: dict[int, VoiceClip] = {}         # fertige Ansagen fuer noch nicht gestartete Decks
        self._narr_for: dict[int, asyncio.Task] = {}   # laufende Narrator-Anfragen je Deck
        self._speaking = False
        self._dj_text = ""
        self._closed = False
        self._started_at = 0.0
        self._pause_pending = False      # Pause waehrend LOADING: nach dem Laden anwenden
        # Zusatz-Kontext fuer den Narrator (WP5: Stimmung des laufenden Titels, Uhrzeit,
        # "seit N Tagen nicht gehoert"): fn(prev, next) -> dict oder Awaitable[dict]
        self.context_provider: Callable[[Track | None, Track], Any] | None = None

    # ------------------------------------------------------------ Lebenszyklus
    async def start(self) -> None:
        """Im laufenden Loop aufrufen (vor dem ersten Befehl). Startet den Positions-Takt."""
        self._loop = asyncio.get_running_loop()
        self._load_lock = asyncio.Lock()
        if self._ticker is None:
            self._ticker = self._loop.create_task(self._tick(), name="djqwen-position")

    async def close(self) -> None:
        self._closed = True
        self._invalidate_radio()
        self._gen += 1
        tasks = list(self._tasks) + [t for t in (self._ticker, self._refill) if t is not None]
        for t in tasks:
            t.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)
        self._tasks.clear()
        self._ticker = self._refill = None

    def _ensure_loop(self) -> None:
        if self._loop is None:
            self._loop = asyncio.get_running_loop()
            self._load_lock = asyncio.Lock()
            self._ticker = self._loop.create_task(self._tick(), name="djqwen-position")

    def handle_engine_event(self, event: Event) -> None:
        """EventSink fuer ``engine.*`` – thread-sicher (Engine ruft aus dem Mixer-Thread)."""
        loop = self._loop
        if loop is None or loop.is_closed() or self._closed:
            return
        try:
            loop.call_soon_threadsafe(self._on_engine_event, event)
        except RuntimeError:      # Loop beendet
            pass

    # ------------------------------------------------------------ Eigenschaften
    @property
    def state(self) -> PlayState:
        return self._state

    @property
    def current(self) -> QueueItem | None:
        return self._current

    def snapshot(self) -> dict:
        cur = self._current
        return {
            "state": self._state.value,
            "track": cur.track.to_json() if cur else None,
            "queue_item_id": cur.id if cur else None,
            "position": round(self._position(), 3),
            "duration": round(self._duration(), 3),
            "volume": round(self.engine.volume),
            "shuffle": self.queue.shuffle,
            "repeat": self.queue.repeat.value,
            "dj_mode": self.dj_mode,
            "queue": self.queue.to_json(),
            # Nur "audio" kennt der Controller; den Rest (und bpm/cache_bytes) ergaenzt WP5.
            "health": {"audio": self.engine.audio_ok, "jellyfin": None, "llm": None, "tts": None},
            "dj": {"speaking": self._speaking, "text": self._dj_text},
            "bpm": None,
            "cache_bytes": None,
        }

    def _position(self) -> float:
        if self._current is None or self._current_deck is None:
            return 0.0
        return self.engine.position

    def _duration(self) -> float:
        if self._current is None:
            return 0.0
        if self._current_deck is not None and self.engine.deck_id == self._current_deck:
            d = self.engine.duration
            if d > 0:
                return d
        return float(self._current.track.duration or 0.0)

    # ------------------------------------------------------------ Befehle (API §3)
    async def play_now(self, track: Track, *, radio: bool = False) -> QueueItem:
        self._ensure_loop()
        self._invalidate_radio()
        if radio:
            self.dj_mode = True
        item = QueueItem(track=track, origin="user")
        self._user_switch()
        self._retire_current()
        await self._start_item(item, narrate=False)
        return item

    async def play_queued(self, item: QueueItem) -> None:
        self._invalidate_radio()
        self._user_switch()
        self._retire_current()
        await self._start_item(item, narrate=False)

    async def edit_queue(self, action: str, values: list[str], tracks: list[Track]) -> None:
        """Vor jeder Aenderung die komplette Auswahl pruefen. Undo gilt nur bis zum Titelwechsel."""
        before = list(self.queue.upcoming)
        ids = [it.id for it in before]
        if action == "undo":
            if self._undo is None or ids != self._undo[1]:
                raise ValueError("Die Warteschlange hat sich inzwischen geändert.")
            self.queue.clear()
            self.queue.add_items(self._undo[0])
            self._undo = None
        elif action == "remove":
            if not set(values).issubset(ids):
                raise ValueError("Ein Titel ist nicht mehr in der Warteschlange.")
            for key in values:
                self.queue.remove(key)
            self._undo = before, [it.id for it in self.queue.upcoming]
        elif action == "replace":
            self.queue.clear()
            self.queue.add(tracks[1:])
            await self.play_now(tracks[0])
            return
        else:
            self.queue.add(tracks, index=0 if action == "next" else None)
        await self._queue_changed(autoplay=action in ("next", "end"))

    async def play_next(self, track: Track) -> QueueItem:
        self._ensure_loop()
        item = self.queue.add([track], "user", index=0)[0]
        await self._queue_changed(autoplay=True)
        return item

    async def enqueue(self, tracks: list[Track], origin: str = "user") -> list[QueueItem]:
        self._ensure_loop()
        items = self.queue.add(tracks, origin)
        await self._queue_changed(autoplay=True)
        return items

    async def remove(self, item_id: str) -> bool:
        ok = self.queue.remove(item_id) is not None
        if ok:
            await self._queue_changed()
        return ok

    async def move(self, item_id: str, index: int) -> bool:
        ok = self.queue.move(item_id, index)
        if ok:
            await self._queue_changed()
        return ok

    async def clear_queue(self) -> None:
        self.queue.clear()
        await self._queue_changed()

    async def next(self) -> None:
        self._ensure_loop()
        self._user_switch()
        prep = self._prep
        if prep is not None and prep.committing and prep.deck is None:
            # Nachfolger wird gerade in die Engine gelegt: kurz abwarten, dann ueberblenden
            pending = [t for t in (prep.task, *prep.tasks) if t is not None and not t.done()]
            if pending:
                await asyncio.wait(pending, timeout=self.settings.skip_commit_wait)
            prep = self._prep
        if (prep is not None and prep.deck is not None and self._current is not None
                and prep.item is not self._current and self.engine.has_next):
            # Nachfolger liegt schon in der Engine: kurz ueberblenden
            if self._state == PlayState.PAUSED:
                self._set_state(PlayState.PLAYING)
            self.engine.crossfade_now(self.settings.skip_crossfade)
            return
        item = self.queue.peek_next(self._current, auto=False)
        if item is None and self.dj_mode:
            epoch = self._radio_epoch
            await self._dj_refill()
            if epoch != self._radio_epoch:
                return
            item = self.queue.peek_next(self._current, auto=False)
        if item is None:
            await self.stop()
            return
        ready = prep.playable if prep is not None and prep.item is item else None
        self._retire_current()
        await self._start_item(item, narrate=False, fade_in=self.settings.skip_fade_in,
                               playable=ready)

    async def previous(self) -> None:
        self._ensure_loop()
        self._user_switch()
        if self._current is not None and (self._position() > self.settings.restart_threshold
                                          or not self.queue.history):
            await self.seek(0.0)
            return
        item = self.queue.pop_history()
        if item is None:
            return
        if self._current is not None:
            self.queue.add_items([self._current], index=0)
            self._current = None
        await self._start_item(item, narrate=False, fade_in=self.settings.skip_fade_in)

    async def toggle(self) -> None:
        if self._state == PlayState.PLAYING:
            await self.pause()
        else:
            await self.resume()

    async def pause(self) -> None:
        if self._state == PlayState.PLAYING:
            self.engine.pause(self.settings.pause_fade)
            self._set_state(PlayState.PAUSED)
        elif self._state == PlayState.LOADING:
            self._pause_pending = True           # greift, sobald der Titel geladen ist

    async def resume(self) -> None:
        self._ensure_loop()
        if self._state == PlayState.LOADING:
            self._pause_pending = False
        elif self._state == PlayState.PAUSED:
            self.engine.resume(self.settings.resume_fade)
            self._set_state(PlayState.PLAYING)
        elif self._state == PlayState.STOPPED:
            await self._play_from_stopped()

    async def stop(self) -> None:
        self._ensure_loop()
        self._invalidate_radio()
        self._gen += 1
        self._user_switch()
        self._cancel_prep()
        cur = self._current
        self._current = None
        self._current_deck = None
        self._ending_seen = False
        if cur is not None:                   # Play setzt danach mit diesem Titel fort
            self.queue.add_items([cur], index=0)
        self._set_state(PlayState.STOPPED, force=True)
        self._emit_queue()
        assert self._load_lock is not None
        async with self._load_lock:
            self.engine.stop(self.settings.stop_fade)

    async def seek(self, seconds: float) -> None:
        if self._current is None or self._current_deck is None:
            return
        self.engine.seek(max(0.0, float(seconds)))   # pausiert bleibt pausiert
        self._emit("position", position=max(0.0, float(seconds)), duration=self._duration())

    async def set_volume(self, percent: float) -> None:
        self.engine.set_volume(percent)
        self._emit_state()

    async def set_shuffle(self, on: bool) -> None:
        self.queue.set_shuffle(on)
        await self._queue_changed(emit=False)
        self._emit_state()

    async def set_repeat(self, mode: RepeatMode | str) -> None:
        self.queue.set_repeat(RepeatMode(mode))
        await self._queue_changed(emit=False)
        self._emit_state()

    def _invalidate_radio(self) -> None:
        self._radio_epoch += 1
        self._undo = None
        # Nur die Suche abbrechen, nie einen schon laufenden Deckwechsel.
        for request in self._radio_requests:
            request.cancel()
        self._refill = None

    async def set_dj_mode(self, on: bool) -> None:
        self._ensure_loop()
        if not on:
            self._invalidate_radio()
        self.dj_mode = bool(on)
        self._emit_state()
        if self.dj_mode:
            if self._state == PlayState.STOPPED and self._current is None:
                await self._play_from_stopped()
            else:
                self._maybe_refill()

    # ------------------------------------------------------------ Starten
    def _user_switch(self) -> None:
        """Nutzer wechselt/stoppt: laufende Ansage abbrechen, gemerkte Pause verwerfen."""
        self._pause_pending = False
        self.engine.cancel_voice()

    def _enter_playing(self) -> None:
        """Titel ist geladen: PLAYING – oder PAUSED, falls waehrend LOADING pausiert wurde."""
        if self._pause_pending:
            self._pause_pending = False
            self.engine.pause(0.0)
            self._set_state(PlayState.PAUSED)
        else:
            self._set_state(PlayState.PLAYING)

    def _retire_current(self) -> None:
        """Aktueller Titel wird abgeloest (Nutzer): in den Verlauf."""
        if self._current is not None:
            self.queue.push_history(self._current)
            self._current = None

    async def _play_from_stopped(self) -> None:
        item = self.queue.peek_next(None, auto=False)
        if item is None and self.dj_mode:
            epoch = self._radio_epoch
            await self._dj_refill()
            if epoch != self._radio_epoch or self._current is not None:
                return
            item = self.queue.peek_next(None, auto=False)
            if item is None:
                self._emit("error", where="dj", message="Bitte zuerst einen Titel oder Interpreten auswählen.")
        if item is None:
            return
        await self._start_item(item, narrate=self.settings.narrate_on_start)

    async def _start_item(self, item: QueueItem, *, narrate: bool, fade_in: float = 0.0,
                          playable: Playable | None = None) -> None:
        """``item`` jetzt spielen (Materialisieren -> engine.load). Fehler -> naechster Titel."""
        self._gen += 1
        gen = self._gen
        self._undo = None
        self._cancel_prep()
        failures = 0
        prev_track = self.queue.history[-1].track if self.queue.history else None
        while item is not None:
            self.queue.take(item)
            self._current = item
            self._current_deck = None
            self._ending_seen = False
            self._set_state(PlayState.LOADING)
            self._emit_queue()
            narr = self._spawn(self._narrate(prev_track, item)) if narrate else None
            try:
                if playable is None:
                    playable = await self.materializer(item.track)
                if gen != self._gen:
                    return
                deck = await self._engine_load(playable, gen, fade_in)
                if deck is None:
                    return
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # noqa: BLE001 – Titel ueberspringen, nie haengen
                if narr is not None:
                    narr.cancel()
                if gen != self._gen:
                    return
                failures += 1
                playable = None
                self._report_error(item, exc)
                self._current = None
                if failures >= self.settings.max_failures:
                    break
                item = self.queue.peek_next(None, auto=False)
                if item is None and self.dj_mode:
                    await self._dj_refill()
                    if gen != self._gen:
                        return
                    item = self.queue.peek_next(None, auto=False)
                continue
            self._failures = 0
            self._current_playable = playable
            self._register(deck, item)
            self._current_deck = deck
            self._started_at = self._now()
            self._enter_playing()
            self._emit("track", track=item.track.to_json(), queue_item_id=item.id)
            if narr is not None:
                self._attach_narration(deck, narr)
            self._replay_orphans(deck)
            self._after_track_start()
            return
        # nichts (mehr) spielbar
        self._current = None
        self._current_deck = None
        self._set_state(PlayState.STOPPED)
        async with self._lock():
            self.engine.stop(self.settings.stop_fade)

    def _now(self) -> float:
        return self._loop.time() if self._loop is not None else 0.0

    def _lock(self) -> asyncio.Lock:
        assert self._load_lock is not None
        return self._load_lock

    async def _engine_load(self, playable: Playable, gen: int, fade_in: float) -> int | None:
        """``engine.load`` unter dem Lade-Lock. None = inzwischen ueberholt (Stop/anderer Titel)."""
        async with self._lock():
            if gen != self._gen:
                return None
            deck = await asyncio.to_thread(self.engine.load, playable, fade_in=fade_in)
            if gen != self._gen:
                # Waehrend des (bis zu load_wait langen) Ladens kam Stop/Skip: das gerade
                # installierte Deck verwerfen. Wir halten den Lock -> nichts Neueres ist geladen.
                self.engine.stop(self.settings.skip_fade_in)
                return None
            return deck

    def _after_track_start(self) -> None:
        self._emit_queue()
        self._maybe_refill()
        self._schedule_prep()

    # ------------------------------------------------------------ Vorladen
    def _desired_next(self) -> QueueItem | None:
        if self._current is None:
            return None
        return self.queue.peek_next(self._current, auto=True)

    def _schedule_prep(self) -> None:
        if self._closed:
            return
        want = self._desired_next()
        prep = self._prep
        if prep is not None and prep.item is want and prep.gen == self._gen:
            return
        self._cancel_prep()
        if want is None:
            return
        prep = _Prep(item=want, gen=self._gen)
        self._prep = prep
        prep.task = self._spawn(self._run_prep(prep))

    def _cancel_prep(self) -> None:
        prep, self._prep = self._prep, None
        if prep is None:
            return
        for t in [prep.task, prep.narr, *prep.tasks]:
            if t is not None and not t.done():
                t.cancel()
        if prep.deck is not None:
            self._decks.pop(prep.deck, None)
            self._clips.pop(prep.deck, None)
            if self.engine.has_next:
                self.engine.queue_next(None)
        # Ein noch laufendes engine.queue_next nimmt _commit_prep beim Abbruch selbst zurueck
        # (es haelt dabei den Lade-Lock, s. _queue_next_guarded).

    async def _run_prep(self, prep: _Prep) -> None:
        item = prep.item
        try:
            if item is self._current and self._current_playable is not None:
                playable = self._current_playable          # Repeat ONE
            else:
                playable = await self.materializer(item.track)
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001
            if self._prep is not prep:
                return
            self._report_error(item, exc)
            self._prep = None
            self._failures += 1
            if item is not self._current:
                self.queue.remove(item.id)
                self._emit_queue()
            if self._failures < self.settings.max_failures:
                self._schedule_prep()
            elif self._current_deck is None:
                self._set_state(PlayState.STOPPED)
            return
        if self._prep is not prep:
            return
        prep.playable = playable
        if self._ending_seen or self._current_deck is None:
            await self._commit_prep(prep)

    async def _commit_prep(self, prep: _Prep) -> None:
        """Nachfolger in die Engine: vormerken (Crossfade) oder – wenn nichts mehr laeuft – laden."""
        if prep.committing or prep.playable is None or self._prep is not prep:
            return
        prep.committing = True
        prev = self._current
        if self._current_deck is None:
            # aktueller Titel ist schon zu Ende: direkt starten
            self._prep = None
            item = prep.item
            gen = self._gen
            self.queue.take(item)
            self._current = item
            self._set_state(PlayState.LOADING)
            try:
                deck = await self._engine_load(prep.playable, gen, 0.0)
            except Exception as exc:  # noqa: BLE001
                self._report_error(item, exc)
                self._current = None
                self.queue.remove(item.id)
                next_item = self.queue.peek_next(None, auto=False)
                if next_item is not None:
                    await self._start_item(next_item, narrate=False)
                else:
                    self._set_state(PlayState.STOPPED)
                return
            if deck is None:
                return
            self._failures = 0
            self._current_playable = prep.playable
            self._register(deck, item)
            self._current_deck = deck
            self._started_at = self._now()
            self._ending_seen = False
            self._enter_playing()
            self._emit("track", track=item.track.to_json(), queue_item_id=item.id)
            self._replay_orphans(deck)
            self._after_track_start()
            return
        try:
            async with self._lock():
                if self._prep is not prep:
                    return
                fade = transition_seconds(self.engine.settings.crossfade,
                                          prev.track if prev else None, prep.item.track)
                deck = await self._queue_next_guarded(prep.playable, fade)
        except Exception as exc:  # noqa: BLE001 – Datei kaputt: naechsten Kandidaten nehmen
            if self._prep is not prep:
                return
            self._report_error(prep.item, exc)
            self._prep = None
            if prep.item is not self._current:
                self.queue.remove(prep.item.id)
                self._emit_queue()
            self._failures += 1
            if self._failures < self.settings.max_failures:
                self._schedule_prep()
            return
        if self._prep is not prep or deck is None:
            if deck is not None and self._prep is None:
                self.engine.queue_next(None)
            return
        prep.deck = deck
        self._register(deck, prep.item)
        narr = self._spawn(self._narrate(prev.track if prev else None, prep.item))
        prep.narr = narr
        self._attach_narration(deck, narr)
        self._replay_orphans(deck)

    async def _queue_next_guarded(self, playable: Playable, crossfade: float | None = None) -> int | None:
        """``engine.queue_next`` im Thread – abbruchfest: Wird die Aufgabe abgebrochen
        (Stop/Skip/Queue-Aenderung), laeuft der Thread trotzdem zu Ende. Dann wird hier – noch
        unter dem Lade-Lock, also vor dem Stop/Load des Abbrechenden – auf ihn gewartet und
        der vorgemerkte Nachfolger wieder verworfen. Sonst laege ein verwaister Nachfolger in
        der Engine (Musik nach Stop, falscher Titel nach Skip)."""
        fut = asyncio.ensure_future(asyncio.to_thread(self.engine.queue_next, playable, crossfade))
        try:
            return await asyncio.shield(fut)
        except asyncio.CancelledError:
            try:
                deck = await fut
            except BaseException:  # noqa: BLE001 – Fehler des verworfenen Vormerkens egal
                deck = None
            if deck is not None:
                self.engine.withdraw(deck)
            raise

    # ------------------------------------------------------------ Narrator
    async def _narrate(self, prev: Track | None, item: QueueItem) -> VoiceClip | None:
        if self.narrator is None:
            return None
        ctx: dict[str, Any] = {
            "origin": item.origin,
            "dj_mode": self.dj_mode,
            "first": prev is None,
            # Track-Objekte, neuester zuerst (so erwartet sie der Moderator)
            "history": list(reversed(self.queue.history_tracks(5))),
            "upcoming": [it.track.title for it in self.queue.upcoming[:3]],
        }
        if self.context_provider is not None:
            try:
                extra = self.context_provider(prev, item.track)
                if asyncio.iscoroutine(extra) or isinstance(extra, asyncio.Future):
                    extra = await extra
                if isinstance(extra, dict):
                    ctx.update(extra)
            except asyncio.CancelledError:
                raise
            except Exception:  # noqa: BLE001 – Kontext ist Beiwerk, Ansage kommt trotzdem
                log.warning("Narrator-Kontext fehlgeschlagen", exc_info=True)
        try:
            return await asyncio.wait_for(self.narrator.transition(prev, item.track, ctx),
                                          timeout=self.settings.narrator_timeout)
        except asyncio.TimeoutError:
            log.info("Narrator zu langsam (> %.1f s) – Uebergang ohne Ansage",
                     self.settings.narrator_timeout)
            return None
        except asyncio.CancelledError:
            raise
        except Exception as exc:  # noqa: BLE001
            log.warning("Narrator-Fehler: %s", exc)
            self._emit("error", message=f"Moderation fehlgeschlagen: {exc}", where="narrator")
            return None

    def _attach_narration(self, deck: int, task: asyncio.Task) -> None:
        self._narr_for[deck] = task

        def done(t: asyncio.Task) -> None:
            if self._narr_for.get(deck) is t:
                del self._narr_for[deck]
            if t.cancelled() or t.exception() is not None:
                return
            clip = t.result()
            if clip is None:
                return
            if deck == self._current_deck:
                self._say_if_fresh(clip)
            elif deck in self._decks:
                self._clips[deck] = clip

        task.add_done_callback(done)

    def _say_if_fresh(self, clip: VoiceClip) -> None:
        # Ansage nur, solange der neue Titel noch frisch ist (sonst passt sie nicht mehr)
        if self._now() - self._started_at > self.settings.voice_latest:
            log.info("Ansage kam zu spaet – verworfen")
            return
        self.engine.say(clip, self.settings.duck_db)

    # ------------------------------------------------------------ DJ-Modus
    def _maybe_refill(self) -> None:
        if (not self.dj_mode or self.next_provider is None or self._closed
                or len(self.queue.upcoming) >= self.settings.dj_refill_below):
            return
        if self._refill is not None and not self._refill.done():
            return
        self._refill = self._spawn(self._dj_refill_and_continue())

    async def _dj_refill_and_continue(self) -> None:
        added = await self._dj_refill()
        if added and self._state == PlayState.STOPPED and self._current is None and self.dj_mode:
            await self._play_from_stopped()

    async def _dj_refill(self) -> int:
        if self.next_provider is None or not self.dj_mode:
            return 0
        epoch = self._radio_epoch
        cur = self._current.track if self._current else None
        request = asyncio.create_task(self.next_provider.next_tracks(
            self.queue.history_tracks(50), cur, self.settings.dj_batch))
        self._radio_requests.add(request)
        try:
            tracks = await asyncio.wait_for(request, timeout=self.settings.dj_timeout)
        except asyncio.CancelledError:
            if epoch != self._radio_epoch and not asyncio.current_task().cancelling():
                return 0
            raise
        except Exception as exc:  # noqa: BLE001
            log.warning("DJ-Nachschub fehlgeschlagen: %s", exc)
            self._emit("error", message=f"DJ-Nachschub fehlgeschlagen: {exc}", where="dj")
            return 0
        finally:
            self._radio_requests.discard(request)
        if self._closed or not self.dj_mode or epoch != self._radio_epoch:
            return 0
        known = {str(it.track.ref) for it in self.queue.upcoming}
        if cur is not None:
            known.add(str(cur.ref))
        fresh = [t for t in tracks or [] if str(t.ref) not in known]
        if not fresh:
            return 0
        self.queue.add(fresh, "dj")
        await self._queue_changed()
        self._emit_state()
        return len(fresh)

    # ------------------------------------------------------------ Engine-Ereignisse
    def _register(self, deck: int, item: QueueItem) -> None:
        self._decks[deck] = item

    def _replay_orphans(self, deck: int) -> None:
        for ev in self._orphans.pop(deck, []):
            self._on_engine_event(ev)

    def _on_engine_event(self, ev: Event) -> None:
        try:
            self._dispatch(ev)
        except Exception:  # noqa: BLE001
            log.exception("Fehler bei Engine-Ereignis %s", ev.type)

    def _dispatch(self, ev: Event) -> None:
        t, d = ev.type, ev.data
        if t == "engine.error":
            self._emit("error", message=redact(d.get("message", "Audiofehler")),
                       where=str(d.get("where") or "audio"))
            if d.get("where") == "audio":
                self._emit_state()
            return
        if t == "engine.voice_started":
            self._speaking, self._dj_text = True, str(d.get("text", ""))
            self._emit("dj", speaking=True, text=self._dj_text, kind=d.get("kind", ""))
            return
        if t == "engine.voice_finished":
            self._speaking = False
            self._emit("dj", speaking=False, text=str(d.get("text", "")), kind=d.get("kind", ""))
            return
        deck = d.get("deck")
        if not isinstance(deck, int):
            return
        if deck not in self._decks:
            # Noch nicht registriert (engine.load/queue_next kehrt gerade zurueck) – puffern und
            # nach _register nachliefern. Gilt auch fuer track_ending: kurze Titel
            # (<= crossfade + prepare_seconds) melden es schon im ersten Block.
            bucket = self._orphans.setdefault(deck, [])
            bucket.append(ev)
            if len(self._orphans) > 32:
                self._orphans.pop(next(iter(self._orphans)))
            return
        if t == "engine.track_ending":
            if deck == self._current_deck:
                self._ending_seen = True
                prep = self._prep
                if prep is None:
                    self._maybe_refill()
                    self._schedule_prep()
                elif prep.playable is not None and prep.deck is None:
                    prep.tasks.append(self._spawn(self._commit_prep(prep)))
        elif t == "engine.track_started":
            if deck != self._current_deck:
                self._on_crossfade_started(deck)
        elif t == "engine.track_finished":
            self._decks.pop(deck, None)
            self._clips.pop(deck, None)
            if deck == self._current_deck and d.get("reason") in ("eof", "error"):
                self._on_current_ended()

    def _on_crossfade_started(self, deck: int) -> None:
        item = self._decks[deck]
        prev = self._current
        if prev is not None:
            self.queue.push_history(prev)
        prep = self._prep
        if prep is not None and prep.deck == deck:
            self._current_playable = prep.playable
            self._prep = None
        self.queue.take(item)
        self._current = item
        self._current_deck = deck
        self._started_at = self._now()
        self._ending_seen = False
        self._failures = 0
        self._set_state(PlayState.PLAYING)
        self._emit("track", track=item.track.to_json(), queue_item_id=item.id)
        clip = self._clips.pop(deck, None)
        if clip is not None:
            self.engine.say(clip, self.settings.duck_db)
        self._after_track_start()

    def _on_current_ended(self) -> None:
        """Aktueller Titel ist zu Ende, ohne dass ein Nachfolger uebernommen hat."""
        cur = self._current
        if cur is not None:
            self.queue.push_history(cur)
        self._current = None
        self._current_deck = None
        self._ending_seen = False
        prep = self._prep
        if prep is not None and prep.item is cur:      # Repeat ONE ohne Engine-Vormerkung
            prep = None
            self._cancel_prep()
        if prep is not None:
            # Nachfolger wird noch beschafft: LOADING, _run_prep startet ihn dann direkt
            self._set_state(PlayState.LOADING)
            self._emit_queue()
            if prep.playable is not None and not prep.committing:
                self._spawn(self._commit_prep(prep))
            return
        if cur is not None and self.queue.repeat == RepeatMode.ONE:
            item: QueueItem | None = cur
        else:
            item = self.queue.peek_next(None, auto=False)
        if item is not None:
            self._spawn(self._start_item(item, narrate=False))
        elif self.dj_mode and self.next_provider is not None:
            self._set_state(PlayState.LOADING)
            self._spawn(self._dj_refill_and_continue_or_stop())
        else:
            self._set_state(PlayState.STOPPED)
            self._emit_queue()

    async def _dj_refill_and_continue_or_stop(self) -> None:
        added = await self._dj_refill()
        if added and self._current is None:
            await self._play_from_stopped()
        elif self._current is None:
            self._set_state(PlayState.STOPPED)

    # ------------------------------------------------------------ Hilfen
    async def _queue_changed(self, emit: bool = True, autoplay: bool = False) -> None:
        if emit:
            self._emit_queue()
        if self._current is not None:
            self._schedule_prep()
            self._maybe_refill()
        elif autoplay and self._state == PlayState.STOPPED and self.queue.upcoming:
            # nichts laeuft und es kommt etwas dazu: losspielen
            await self._play_from_stopped()

    def _report_error(self, item: QueueItem, exc: BaseException) -> None:
        msg = redact(f"{item.track.title or item.track.ref}: {exc}")
        log.warning("Titel nicht spielbar – uebersprungen: %s", msg)
        self._emit("error", message=msg, where="playback")

    def _set_state(self, state: PlayState, *, force: bool = False) -> None:
        if state != self._state or force:
            self._state = state
            self._emit_state()

    def _emit_state(self) -> None:
        self._emit("state", **self.snapshot())

    def _emit_queue(self) -> None:
        self._emit("queue", **self.queue.to_json())

    def _emit(self, type_: str, **data) -> None:
        try:
            self._events(Event(type_, data))
        except Exception:  # noqa: BLE001
            log.exception("EventSink fehlgeschlagen (%s)", type_)

    def _spawn(self, coro: Coroutine[Any, Any, Any] | Awaitable[Any]) -> asyncio.Task:
        task = asyncio.ensure_future(coro)
        self._tasks.add(task)

        def done(t: asyncio.Task) -> None:
            self._tasks.discard(t)
            if t.cancelled():
                return
            exc = t.exception()
            if exc is not None:
                log.error("Hintergrundaufgabe fehlgeschlagen", exc_info=exc)
                self._emit("error", message=f"Interner Fehler: {exc}", where="controller")

        task.add_done_callback(done)
        return task

    async def _tick(self) -> None:
        while True:
            await asyncio.sleep(self.settings.position_interval)
            if self._state == PlayState.PLAYING and self._current is not None:
                self._emit("position", position=round(self._position(), 3),
                           duration=round(self._duration(), 3))
