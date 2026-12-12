"""Audio-Engine: zwei Decks + Stimme, Mixer-Thread, Ringpuffer (Pull-Modell).

Aufbau
------
- Jedes **Deck** hat einen eigenen Decoder-Thread, der bis zu ``decode_ahead`` Sekunden
  PCM vorausdekodiert (dabei Anfangsstille trimmt und am Dateiende die Endstille misst).
- Der **Mixer-Thread** fuehrt Befehle aus (thread-sichere Befehlsliste), mischt Bloecke a
  ``BLOCK_FRAMES`` (Decks mit Crossfade-/Schnitt-Huellkurven, Lautheitsangleichung,
  Pause-/Seek-Rampe, Ducking, Stimme, Lautstaerke, Limiter) und schreibt sie in den Ringpuffer.
- Der **PortAudio-Callback** (``output.py``) kopiert nur aus dem Ringpuffer.

Position = gezaehlte Samples des Decks; ``position`` beruecksichtigt, was noch im Ringpuffer
liegt (also das, was gerade wirklich zu hoeren ist).

Interne Ereignisse (``engine.*``, gehen nicht an die UI):
``engine.track_started``  {deck, ref, title, position, duration, crossfade}
``engine.track_ending``   {deck, ref, remaining}
``engine.track_finished`` {deck, ref, reason: eof|crossfade|replaced|stopped|error, position}
``engine.error``          {deck, message, where}
``engine.voice_started`` / ``engine.voice_finished`` {text, kind}   (Erweiterung)
"""

from __future__ import annotations

import itertools
import logging
import math
import threading
import time
from collections import deque
from dataclasses import dataclass
from typing import Callable

import numpy as np

from djqwen.model import (BLOCK_FRAMES, CHANNELS, SAMPLE_RATE, Event, EventSink, MediaError,
                          PcmTap, PlayState, Playable, VoiceClip)

from .decoder import Decoder, db_to_lin, estimate_lufs, first_loud_frame, last_loud_frame, \
    sample_lufs
from .output import AudioOutput, NullOutput, SoundDeviceOutput

log = logging.getLogger(__name__)

SR = SAMPLE_RATE


@dataclass(slots=True)
class EngineSettings:
    """Einstellungen der Engine (WP5 baut sie aus Config/Env)."""
    crossfade: float = 6.0              # s, 0 = lueckenlos ohne Ueberblendung
    min_crossfade: float = 1.0          # s, kuerzer wird nicht uebergeblendet (ausser Titel zu kurz)
    target_lufs: float = -14.0
    normalize: bool = True
    max_boost_db: float = 9.0
    max_cut_db: float = 18.0
    prepare_seconds: float = 30.0       # track_ending so lange VOR Beginn des Crossfades
    silence_threshold_db: float = -50.0
    trim_lead: bool = True              # Anfangsstille neuer Titel ueberspringen
    max_lead_trim: float = 10.0
    tail_detect: bool = True            # Endstille erkennen (Crossfade beginnt frueher)
    cut_fade: float = 0.25              # Ausblenden bei load() ueber laufendem Titel (Skip)
    seek_fade: float = 0.04
    seek_timeout: float = 30.0          # Seek/Neuoeffnen haengt laenger -> Deck endet mit Fehler
    min_ramp: float = 0.005             # Mindestrampe gegen Knackser
    duck_attack: float = 0.35
    duck_release: float = 0.9
    volume: float = 100.0               # Prozent
    max_volume: float = 300.0
    limiter_ceiling: float = 0.97
    limiter_release: float = 0.3
    ring_seconds: float = 0.12          # Ringpuffer (Latenz zwischen Mixer und Geraet)
    decode_ahead: float = 25.0          # s Vorlauf je Deck (wird auf >= crossfade + 15 angehoben)
    ready_seconds: float = 0.5          # so viel Puffer, bevor ein Deck als bereit gilt
    load_wait: float = 5.0              # load(): max. so lange auf den ersten Puffer warten
    stream_lufs_seconds: float = 20.0   # Streams: Lautheit aus den ersten N Sekunden schaetzen


# --------------------------------------------------------------------------- Bausteine
class RingBuffer:
    """Ein-Schreiber/Ein-Leser-Ringpuffer fuer Stereo-float32. Lock-frei (GIL + monotone
    Zaehler: nur der Mixer schreibt ``w``, nur der Callback schreibt ``r``)."""

    def __init__(self, capacity: int) -> None:
        self.cap = int(capacity)
        self._buf = np.zeros((self.cap, CHANNELS), dtype=np.float32)
        self.w = 0
        self.r = 0
        self.underruns = 0

    def fill(self) -> int:
        return self.w - self.r

    def free(self) -> int:
        return self.cap - (self.w - self.r)

    def write(self, block: np.ndarray) -> None:
        n = len(block)
        i = self.w % self.cap
        first = min(n, self.cap - i)
        self._buf[i:i + first] = block[:first]
        if first < n:
            self._buf[: n - first] = block[first:]
        self.w += n

    def read_into(self, out: np.ndarray) -> int:
        want = len(out)
        n = min(self.w - self.r, want)
        if n > 0:
            i = self.r % self.cap
            first = min(n, self.cap - i)
            out[:first] = self._buf[i:i + first]
            if first < n:
                out[first:n] = self._buf[: n - first]
        if n < want:
            out[n:] = 0.0
            self.underruns += 1
        self.r += n
        return n


class Ramp:
    """Gain-Rampe pro Sample. ``shape='eq'`` = Equal-Power (sin/cos), sonst linear."""

    __slots__ = ("value", "target", "start", "total", "remaining", "shape")

    def __init__(self, value: float = 1.0) -> None:
        self.value = float(value)
        self.target = float(value)
        self.start = float(value)
        self.total = 0
        self.remaining = 0
        self.shape = "lin"

    @property
    def active(self) -> bool:
        return self.remaining > 0

    def go(self, target: float, frames: int, shape: str = "lin") -> None:
        self.start = self.value
        self.target = float(target)
        self.total = max(0, int(frames))
        self.remaining = self.total
        self.shape = shape
        if self.total == 0:
            self.value = self.target

    def set(self, value: float) -> None:
        self.value = self.target = self.start = float(value)
        self.total = self.remaining = 0

    def take(self, n: int) -> np.ndarray | float:
        if self.remaining <= 0:
            return self.value
        done = self.total - self.remaining
        t = (done + 1 + np.arange(n, dtype=np.float64)) / self.total
        np.minimum(t, 1.0, out=t)
        a, b = self.start, self.target
        if self.shape == "eq":
            if b < a:
                v = b + (a - b) * np.cos(t * (np.pi / 2))
            else:
                v = a + (b - a) * np.sin(t * (np.pi / 2))
        else:
            v = a + (b - a) * t
        self.remaining = max(0, self.remaining - n)
        self.value = self.target if self.remaining == 0 else float(v[-1])
        return v.astype(np.float32)

    def at_zero(self) -> bool:
        return not self.active and self.value <= 1e-6


# --------------------------------------------------------------------------- Deck
class Deck:
    """Ein Titel in der Engine: Decoder-Thread fuellt einen Puffer, der Mixer liest."""

    def __init__(self, deck_id: int, playable: Playable, decoder: Decoder,
                 settings: EngineSettings, *, start_frame: int, trim_lead: bool,
                 gain_db: float | None, estimate_gain: bool) -> None:
        self.id = deck_id
        self.playable = playable
        self.track = playable.track
        self.settings = settings
        self._dec = decoder
        self.duration = decoder.duration or float(playable.track.duration or 0.0)
        self.start_frame = start_frame
        self.crossfade: float | None = None        # eigene Ueberblendlaenge als Nachfolger
        self.pos = start_frame                     # nur der Mixer schreibt
        self._cond = threading.Condition()
        self._chunks: deque[tuple[int, np.ndarray]] = deque()
        self._buffered = 0
        self._eof = False
        self.end_frame: int | None = None
        self.effective_end: int | None = None
        self.error: str | None = None
        self._seek_req: float | None = None
        self._gen = 0
        self._closed = False
        self._trim_lead = trim_lead
        self._estimate_gain = estimate_gain
        ahead = max(settings.decode_ahead, settings.crossfade + 15.0)
        self._ahead = int(ahead * SR)
        self._thr = db_to_lin(settings.silence_threshold_db)
        # Lautheitsangleichung: Ziel-Gain (Mixer glaettet)
        self.gain_target = 1.0 if gain_db is None else db_to_lin(gain_db)
        self.gain = self.gain_target
        self.env = Ramp(1.0)        # Crossfade-Huellkurve
        self.cut = Ramp(1.0)        # Schnitt/Stop-Ausblendung
        self.finish_reason = "eof"
        self.ending_sent = False
        self.thread = threading.Thread(target=self._run, name=f"djqwen-deck-{deck_id}",
                                       daemon=True)

    # ------------------------------------------------------------ Decoder-Thread
    def start(self) -> None:
        self.thread.start()

    def _run(self) -> None:
        trimming = self._trim_lead
        trimmed = 0
        max_trim = int(self.settings.max_lead_trim * SR)
        lufs_parts: list[np.ndarray] | None = [] if self._estimate_gain else None
        lufs_frames = 0
        lufs_want = int(self.settings.stream_lufs_seconds * SR)
        try:
            while True:
                with self._cond:
                    while (not self._closed and self._seek_req is None
                           and (self._eof or self._buffered >= self._ahead)):
                        self._cond.wait(0.5)
                    if self._closed:
                        return
                    gen = self._gen
                    seek, self._seek_req = self._seek_req, None
                if seek is not None:
                    trimming = False
                    self._dec.seek(seek)
                try:
                    arr = self._dec.read()
                except Exception as exc:  # noqa: BLE001 – Dekodierfehler -> Deck endet mit Fehler
                    log.warning("Deck %s: Dekodierfehler: %s", self.id, exc)
                    with self._cond:
                        if gen == self._gen:
                            self.error = str(exc) or exc.__class__.__name__
                            self._mark_eof(self._dec.pos_frames, None)
                    continue
                if arr is None:
                    self._finish_decoding(gen)
                    if lufs_parts:
                        self._apply_lufs(lufs_parts)
                        lufs_parts = None
                    continue
                if len(arr) == 0:
                    continue
                start = self._dec.pos_frames - len(arr)
                if trimming:
                    idx = first_loud_frame(arr, self._thr)
                    if idx is None and trimmed + len(arr) <= max_trim:
                        trimmed += len(arr)
                        continue
                    trimming = False
                    if idx is not None and trimmed + idx <= max_trim:
                        arr = arr[idx:]
                        start += idx
                if lufs_parts is not None:
                    lufs_parts.append(arr)
                    lufs_frames += len(arr)
                    if lufs_frames >= lufs_want:
                        self._apply_lufs(lufs_parts)
                        lufs_parts = None
                with self._cond:
                    if gen != self._gen or self._seek_req is not None:
                        continue
                    self._chunks.append((start, arr))
                    self._buffered += len(arr)
                    self._cond.notify_all()
        except Exception as exc:  # noqa: BLE001
            log.exception("Deck %s: Decoder-Thread abgestuerzt", self.id)
            with self._cond:
                self.error = str(exc) or exc.__class__.__name__
                self._mark_eof(self._dec.pos_frames, None)
        finally:
            self._dec.close()

    def _apply_lufs(self, parts: list[np.ndarray]) -> None:
        lufs = estimate_lufs(np.concatenate(parts))
        if lufs is not None:
            self.gain_target = db_to_lin(_norm_gain_db(self.settings, lufs))
            log.debug("Deck %s: Lautheit ~%.1f LUFS (Stream-Schaetzung)", self.id, lufs)

    def _finish_decoding(self, gen: int) -> None:
        """Dateiende erreicht: Ende und Endstille aus dem gepufferten Rest bestimmen."""
        with self._cond:
            if gen != self._gen:
                return
            chunks = list(self._chunks)
            end = self._dec.pos_frames
        effective = end
        if self.settings.tail_detect and chunks:
            pcm = np.concatenate([c for _, c in chunks])
            last = last_loud_frame(pcm, self._thr)
            effective = chunks[0][0] + (last if last is not None else 0)
        elif self.playable.tail_silence:
            effective = end - int(self.playable.tail_silence * SR)
        with self._cond:
            if gen != self._gen:
                return
            self._mark_eof(end, effective)

    def _mark_eof(self, end: int, effective: int | None) -> None:
        self._eof = True
        self.end_frame = end
        self.effective_end = effective if effective is not None else end
        self._cond.notify_all()

    # ------------------------------------------------------------ Mixer-Seite
    @property
    def buffered(self) -> int:
        return self._buffered

    @property
    def eof(self) -> bool:
        return self._eof

    def ready(self) -> bool:
        return self._eof or self._buffered >= int(self.settings.ready_seconds * SR)

    def exhausted(self) -> bool:
        return self._eof and self._buffered == 0

    def starving(self, n: int) -> bool:
        return not self._eof and self._buffered < n

    def wait_ready(self, timeout: float) -> bool:
        deadline = time.monotonic() + timeout
        with self._cond:
            while not self.ready() and not self._closed:
                left = deadline - time.monotonic()
                if left <= 0:
                    return False
                self._cond.wait(min(left, 0.1))
        return True

    def wait_data(self, n: int, timeout: float) -> None:
        with self._cond:
            if self.starving(n):
                self._cond.wait(timeout)

    def remaining(self) -> int | None:
        """Frames bis zum (stille-bereinigten) Ende, None = unbekannt."""
        if self.effective_end is not None:
            return self.effective_end - self.pos
        if self.duration > 0:
            tail = int((self.playable.tail_silence or 0.0) * SR)
            return int(self.duration * SR) - tail - self.pos
        return None

    def read(self, n: int, out: np.ndarray) -> int:
        """Bis zu n Frames nach ``out`` (n,2) kopieren (Rest bleibt 0). Gibt Anzahl zurueck."""
        got = 0
        with self._cond:
            while got < n and self._chunks:
                start, arr = self._chunks[0]
                if got == 0 and start != self.pos:
                    self.pos = start              # erster Block nach Seek/Trim
                take = min(n - got, len(arr))
                out[got:got + take] = arr[:take]
                got += take
                if take == len(arr):
                    self._chunks.popleft()
                else:
                    self._chunks[0] = (start + take, arr[take:])
            self._buffered -= got
            if got:
                self._cond.notify_all()
        self.pos += got
        return got

    def request_seek(self, seconds: float) -> None:
        with self._cond:
            self._gen += 1
            self._seek_req = max(0.0, seconds)
            self._chunks.clear()
            self._buffered = 0
            self._eof = False
            self.end_frame = self.effective_end = None
            self.error = None
            self._cond.notify_all()
        self.pos = int(seconds * SR)

    def close(self) -> None:
        with self._cond:
            self._closed = True
            self._chunks.clear()
            self._buffered = 0
            self._cond.notify_all()


def _norm_gain_db(settings: EngineSettings, lufs: float) -> float:
    gain = settings.target_lufs - lufs
    return max(-settings.max_cut_db, min(settings.max_boost_db, gain))


# --------------------------------------------------------------------------- Engine
class Engine:
    """Echtzeit-Audio. Alle oeffentlichen Methoden sind thread-sicher; ``load``/``queue_next``
    oeffnen das Medium blockierend (aus asyncio per ``asyncio.to_thread`` aufrufen)."""

    def __init__(self, settings: EngineSettings | None = None, output: AudioOutput | None = None,
                 events: EventSink | None = None, tap: PcmTap | None = None) -> None:
        self.settings = settings or EngineSettings()
        self.output: AudioOutput = output if output is not None else SoundDeviceOutput()
        self._events = events
        self._tap = tap
        s = self.settings
        self._ring = RingBuffer(int(s.ring_seconds * SR) + BLOCK_FRAMES)
        self._lock = threading.Lock()
        self._cmds: list[Callable[[], None]] = []
        self._stop_evt = threading.Event()
        self._thread: threading.Thread | None = None
        self._ids = itertools.count(1)
        # logischer Zustand (sofort sichtbar fuer Aufrufer)
        self._state = PlayState.STOPPED
        self._volume = max(0.0, min(s.max_volume, s.volume))
        self._queued_id: int | None = None
        # Generation der Wiedergabe: load()/stop() zaehlen hoch. Ein queue_next, das VOR einem
        # load()/stop() begonnen hat (Medium oeffnet noch im Thread), ist danach veraltet und
        # wird verworfen – sonst landete sein Befehl hinter dem Stop/Install im Mixer.
        self._epoch = 0
        # Mixer-Zustand (nur Mixer-Thread)
        self._main: Deck | None = None
        self._next: Deck | None = None
        self._fading: list[Deck] = []
        self._music = Ramp(1.0)
        self._want_pause = False
        self._pause_fade = 0.15
        self._resume_fade = 0.15
        self._frozen = False
        self._seek_target: float | None = None
        self._seeking: Deck | None = None
        self._seek_since = 0.0
        self._duck = Ramp(1.0)
        self._voices: deque[tuple[VoiceClip, float]] = deque()
        self._voice: VoiceClip | None = None
        self._voice_pcm: np.ndarray | None = None
        self._voice_i = 0
        self._voice_delay = 0
        self._voice_cut = Ramp(1.0)          # Ausblenden bei cancel_voice()
        self._voice_cancel = False
        self._vol_cur = self._volume / 100.0
        self._lim_gain = 1.0
        self._prev_block: np.ndarray | None = None
        self._prev_marker: tuple[int | None, int] | None = None
        self._tap_failed = False
        self._decks_all: list[Deck] = []
        # Positions-Marker (Ringpuffer-Index -> Deck/Position), fuer ``position``
        self._mlock = threading.Lock()
        self._markers: deque[tuple[int, int | None, int]] = deque()
        self._heard: tuple[int | None, int] = (None, 0)
        self.audio_error: str | None = None

    # ------------------------------------------------------------ Lebenszyklus
    def start(self) -> None:
        if self._thread is not None:
            return
        self._stop_evt.clear()
        try:
            self.output.start(self._pull, on_error=self._output_error)
        except Exception as exc:  # noqa: BLE001 – nie abstuerzen: ohne Ton weiter
            log.warning("Audio-Ausgabe startet nicht: %s – NullOutput", exc)
            self._output_error(f"Audio-Ausgabe startet nicht: {exc}")
            self.output = NullOutput(speed=1.0)
            self.output.ok = False
            self.output.start(self._pull)
        self._thread = threading.Thread(target=self._run, name="djqwen-mixer", daemon=True)
        self._thread.start()

    def close(self) -> None:
        self._stop_evt.set()
        t, self._thread = self._thread, None
        if t is not None:
            t.join(timeout=3.0)
        try:
            self.output.stop()
        except Exception:  # noqa: BLE001
            log.exception("Ausgabe stoppen")
        for d in list(self._decks_all):
            d.close()
        for d in list(self._decks_all):
            d.thread.join(timeout=2.0)
        self._decks_all.clear()
        self._main = self._next = None
        self._fading.clear()
        self._state = PlayState.STOPPED

    def _output_error(self, message: str) -> None:
        self.audio_error = message
        self._emit("engine.error", deck=None, message=message, where="audio")

    def _pull(self, out: np.ndarray) -> int:
        return self._ring.read_into(out)

    # ------------------------------------------------------------ Eigenschaften
    @property
    def state(self) -> PlayState:
        return self._state

    @property
    def volume(self) -> float:
        return self._volume

    @property
    def audio_ok(self) -> bool:
        return bool(getattr(self.output, "ok", False))

    @property
    def deck_id(self) -> int | None:
        d = self._main
        return d.id if d is not None else None

    @property
    def has_next(self) -> bool:
        return self._queued_id is not None

    @property
    def duration(self) -> float:
        d = self._main
        if d is None:
            return 0.0
        if d.duration > 0:
            return d.duration
        return (d.end_frame or 0) / SR

    @property
    def position(self) -> float:
        """Gehoerte Song-Position des aktuellen Titels (s)."""
        d = self._main
        if d is None:
            return 0.0
        r = self._ring.r
        with self._mlock:
            m = self._markers
            while m and m[0][0] <= r:
                _, did, pos = m.popleft()
                self._heard = (did, pos)
            heard_id, heard_pos = self._heard
        pos = heard_pos if heard_id == d.id else d.start_frame
        lat = float(getattr(self.output, "latency", 0.0) or 0.0)
        return max(d.start_frame / SR, pos / SR - lat)

    # ------------------------------------------------------------ Befehle
    def _submit(self, fn: Callable[[], None]) -> None:
        with self._lock:
            self._cmds.append(fn)

    def _make_deck(self, playable: Playable, start_at: float, trim: bool) -> Deck:
        s = self.settings
        dec = Decoder(playable.location, headers=playable.headers)
        try:
            start_frame = 0
            trim_lead = trim and s.trim_lead
            if start_at > 0:
                dec.seek(start_at)
                start_frame = int(start_at * SR)
                trim_lead = False
            elif trim_lead and playable.lead_silence:
                lead = min(playable.lead_silence, s.max_lead_trim)
                dec.seek(lead)
                start_frame = int(lead * SR)
                trim_lead = False
            gain_db: float | None = None
            estimate = False
            if s.normalize:
                lufs = playable.track.loudness_lufs
                if lufs is None and playable.is_local:
                    lufs = sample_lufs(playable.location, dec.duration)
                if lufs is not None:
                    gain_db = _norm_gain_db(s, lufs)
                else:
                    estimate = not playable.is_local
        except Exception:
            dec.close()
            raise
        deck = Deck(next(self._ids), playable, dec, s, start_frame=start_frame,
                    trim_lead=trim_lead, gain_db=gain_db, estimate_gain=estimate)
        with self._lock:      # load/queue_next laufen in verschiedenen Threads
            # noch nicht gestartete Decks (ident None) behalten – sie starten gleich
            self._decks_all = [d for d in self._decks_all
                               if d.thread.ident is None or d.thread.is_alive()] + [deck]
        deck.start()
        return deck

    def load(self, playable: Playable, *, start_at: float = 0.0, fade_in: float = 0.0) -> int:
        """Spielt ``playable`` sofort (laufender Titel wird kurz ausgeblendet). Wirft MediaError."""
        deck = self._make_deck(playable, start_at, trim=start_at <= 0)
        deck.wait_ready(self.settings.load_wait)
        installed = threading.Event()

        def install() -> None:
            self._cmd_install(deck, fade_in)
            installed.set()

        with self._lock:
            self._epoch += 1
            self._state = PlayState.PLAYING
            self._queued_id = None
            self._cmds.append(install)
        if self._thread is not None:
            installed.wait(1.0)         # danach sind position/duration schon die des neuen Titels
        return deck.id

    def queue_next(self, playable: Playable | None, crossfade: float | None = None) -> int | None:
        """Nachfolger fuer den automatischen Crossfade am Titelende (None = Nachfolger verwerfen).
        ``crossfade`` legt die Ueberblendung fuer genau diesen Wechsel fest (None = Einstellung).
        Ersetzt einen bereits vorgemerkten Nachfolger. Wirft MediaError."""
        if playable is None:
            with self._lock:
                self._queued_id = None
                self._cmds.append(lambda: self._cmd_set_next(None))
            return None
        with self._lock:
            epoch = self._epoch
        deck = self._make_deck(playable, 0.0, trim=True)
        if crossfade is not None:
            deck.crossfade = max(0.0, crossfade)
        with self._lock:
            stale = epoch != self._epoch
            if not stale:
                self._queued_id = deck.id
                self._cmds.append(lambda: self._cmd_set_next(deck))
        if stale:
            log.debug("queue_next von load()/stop() ueberholt – Deck %s verworfen", deck.id)
            deck.close()
            return None
        return deck.id

    def withdraw(self, deck_id: int) -> None:
        """Ein per ``queue_next`` vorgemerktes Deck zuruecknehmen – auch wenn es inzwischen schon
        laeuft (Titel war zu Ende -> Direktstart, oder Ueberblendung hat begonnen); dann wird es
        kurz ausgeblendet (``track_finished`` reason=stopped). Andere Decks bleiben unberuehrt."""
        with self._lock:
            if self._queued_id == deck_id:
                self._queued_id = None
            self._cmds.append(lambda: self._cmd_withdraw(deck_id))

    def crossfade_now(self, seconds: float | None = None) -> bool:
        """Sofort zum vorgemerkten Nachfolger ueberblenden. False = keiner vorgemerkt."""
        if self._queued_id is None:
            return False
        secs = self.settings.crossfade if seconds is None else max(0.0, seconds)
        with self._lock:
            self._state = PlayState.PLAYING
            self._cmds.append(lambda: self._cmd_crossfade_now(secs))
        return True

    def pause(self, fade: float = 0.15) -> None:
        with self._lock:
            if self._state != PlayState.PLAYING:
                return
            self._state = PlayState.PAUSED
            self._cmds.append(lambda: self._cmd_pause(True, fade))

    def resume(self, fade: float = 0.15) -> None:
        with self._lock:
            if self._state != PlayState.PAUSED:
                return
            self._state = PlayState.PLAYING
            self._cmds.append(lambda: self._cmd_pause(False, fade))

    def stop(self, fade: float = 0.4) -> None:
        with self._lock:
            self._epoch += 1
            self._state = PlayState.STOPPED
            self._queued_id = None
            self._cmds.append(lambda: self._cmd_stop(fade))

    def seek(self, seconds: float) -> None:
        self._submit(lambda: self._cmd_seek(seconds))

    def set_volume(self, percent: float) -> float:
        self._volume = max(0.0, min(self.settings.max_volume, float(percent)))
        return self._volume

    def say(self, clip: VoiceClip, duck_db: float = -10.0) -> None:
        """Ansage ueber die Musik legen (Musik wird weich abgesenkt). Mehrere Clips -> nacheinander."""
        pcm = _as_stereo(clip.pcm)
        if pcm is None or len(pcm) == 0:
            return
        clip = VoiceClip(pcm=pcm, text=clip.text, kind=clip.kind)
        self._submit(lambda: self._voices.append((clip, duck_db)))

    def cancel_voice(self, fade: float = 0.08) -> None:
        """Laufende Ansage kurz ausblenden und beenden, wartende verwerfen, Ducking loesen.
        Meldet ``engine.voice_finished`` fuer die abgebrochene Ansage."""
        self._submit(lambda: self._cmd_cancel_voice(fade))

    # ------------------------------------------------------------ Befehls-Ausfuehrung (Mixer)
    def _cmd_install(self, deck: Deck, fade_in: float) -> None:
        s = self.settings
        if self._next is not None:
            self._discard(self._next)
            self._next = None
        old = ([self._main] if self._main is not None else []) + self._fading
        self._main = None
        self._fading = []
        silent = self._frozen or self._music.value < 0.05 or self._seeking is not None
        for d in old:
            d.finish_reason = "replaced"
            if silent:
                self._finish(d)
            else:
                d.cut.go(0.0, int(s.cut_fade * SR), "lin")
                self._fading.append(d)
        self._want_pause = False
        self._frozen = False
        self._seek_target = None
        self._seeking = None
        if silent:
            self._music.set(1.0)
        deck.env.set(0.0)
        deck.env.go(1.0, int(max(fade_in, s.min_ramp) * SR), "eq")
        self._main = deck
        self._started(deck, 0.0)

    def _cmd_set_next(self, deck: Deck | None) -> None:
        if self._next is not None:
            self._discard(self._next)
        self._next = deck
        if deck is not None and self._main is None and not self._fading:
            # nichts laeuft (Titel war schon zu Ende): direkt starten
            self._next = None
            deck.env.set(0.0)
            deck.env.go(1.0, int(self.settings.min_ramp * SR), "eq")
            self._main = deck
            self._queued_id = None
            with self._lock:
                if self._state == PlayState.STOPPED:
                    self._state = PlayState.PLAYING
            self._started(deck, 0.0)

    def _cmd_withdraw(self, deck_id: int) -> None:
        if self._next is not None and self._next.id == deck_id:
            self._discard(self._next)
            self._next = None
            return
        main = self._main
        if main is None or main.id != deck_id:
            return
        self._main = None
        main.finish_reason = "stopped"
        main.cut.go(0.0, int(max(self.settings.cut_fade, self.settings.min_ramp) * SR), "lin")
        self._fading.append(main)
        with self._lock:
            if not self._cmds:
                self._state = PlayState.STOPPED

    def _cmd_crossfade_now(self, seconds: float) -> None:
        if self._next is None:
            return
        self._want_pause = False
        self._seek_target = None
        if self._frozen:
            self._frozen = False
        self._start_crossfade(int(seconds * SR))

    def _cmd_pause(self, pause: bool, fade: float) -> None:
        self._want_pause = pause
        if pause:
            self._pause_fade = fade
        else:
            self._resume_fade = fade

    def _cmd_stop(self, fade: float) -> None:
        if self._next is not None:
            self._discard(self._next)
            self._next = None
        old = ([self._main] if self._main is not None else []) + self._fading
        self._main = None
        self._fading = []
        silent = self._frozen or self._music.value < 0.05 or self._seeking is not None
        self._want_pause = False
        self._seek_target = None
        self._seeking = None
        self._music.go(self._music.value, 0)     # Pause-/Seek-Rampe anhalten
        for d in old:
            d.finish_reason = "stopped"
            if silent or fade <= 0:
                self._finish(d)
            else:
                d.cut.go(0.0, int(max(fade, self.settings.min_ramp) * SR), "lin")
                self._fading.append(d)

    def _cmd_cancel_voice(self, fade: float) -> None:
        self._voices.clear()
        if self._voice is None:
            if self._duck.target < 1.0:
                self._duck.go(1.0, int(self.settings.duck_release * SR), "lin")
            return
        if self._voice_i == 0:          # noch nichts zu hoeren -> sofort beenden
            self._end_voice()
            return
        self._voice_cancel = True
        self._voice_cut.go(0.0, max(1, int(max(fade, self.settings.min_ramp) * SR)), "lin")

    def _end_voice(self) -> None:
        clip = self._voice
        self._voice = None
        self._voice_pcm = None
        self._voice_cancel = False
        self._voice_cut.set(1.0)
        if clip is not None:
            self._emit("engine.voice_finished", text=clip.text, kind=clip.kind)
        if not self._voices:
            self._duck.go(1.0, int(self.settings.duck_release * SR), "lin")

    def _cmd_seek(self, seconds: float) -> None:
        if self._main is None:
            return
        dur = self._main.duration
        if dur > 0:
            seconds = min(seconds, max(0.0, dur - 0.5))
        self._seek_target = max(0.0, seconds)

    # ------------------------------------------------------------ Mixer-Thread
    def _run(self) -> None:
        n = BLOCK_FRAMES
        starve_since: float | None = None
        while not self._stop_evt.is_set():
            try:
                with self._lock:
                    cmds, self._cmds = self._cmds, []
                for fn in cmds:
                    fn()
                if self._ring.free() < n:
                    self._stop_evt.wait(n / SR / 4)
                    continue
                if not self.output.realtime:
                    if self._idle():
                        # ohne Echtzeit-Ausgabe keine Stille "auf Vorrat" erzeugen
                        self._flush_prev()
                        self._stop_evt.wait(0.002)
                        continue
                    hungry = self._hungry(n)
                    if hungry is not None:
                        now = time.monotonic()
                        starve_since = starve_since or now
                        if now - starve_since < 2.0:
                            hungry.wait_data(n, 0.002)
                            continue
                    starve_since = None
                self._mix_block(n)
            except Exception as exc:  # noqa: BLE001 – Mixer darf nie sterben
                log.exception("Mixer-Fehler")
                self._emit("engine.error", deck=None, message=f"Mixer-Fehler: {exc}", where="engine")
                self._reset_after_crash()
                self._stop_evt.wait(0.05)

    def _reset_after_crash(self) -> None:
        for d in ([self._main] if self._main else []) + self._fading + ([self._next] if self._next else []):
            d.finish_reason = "error"
            self._finish(d)
        self._main = self._next = None
        self._fading = []
        self._music.set(1.0)
        self._frozen = False
        with self._lock:
            self._state = PlayState.STOPPED
            self._queued_id = None

    def _idle(self) -> bool:
        return (self._main is None and not self._fading and self._voice is None
                and not self._voices and not self._duck.active)

    def _flush_prev(self) -> None:
        if self._prev_block is not None:
            self._limit_and_write(np.zeros_like(self._prev_block), self._prev_marker or (None, 0))
            self._prev_block = None

    def _hungry(self, n: int) -> Deck | None:
        """Nur ohne Echtzeit-Ausgabe: auf Decoder warten statt Stille zu mischen."""
        decks: list[Deck] = []
        if self._main is not None and not self._frozen and self._seeking is None:
            decks.append(self._main)
            nxt = self._next
            rem = self._main.remaining()
            if nxt is not None and not nxt.ready() and (rem is None or rem <= self.settings.crossfade * SR + n):
                decks.append(nxt)
        if self._seeking is not None and not self._seeking.ready():
            decks.append(self._seeking)
        if not self._frozen:
            decks.extend(self._fading)
        for d in decks:
            if d is self._next or d is self._seeking:
                if not d.ready():
                    return d
            elif d.starving(n):
                return d
        return None

    def _update_transport(self) -> None:
        """Pause/Resume/Seek als Zustandsautomat ueber die Musik-Rampe."""
        s = self.settings
        main = self._main
        if main is None:
            if not self._fading:
                self._music.set(1.0)
                self._frozen = False
            return
        if self._seek_target is not None:
            if self._music.at_zero() or self._frozen:
                for d in self._fading:
                    self._finish(d)
                self._fading = []
                main.env.set(1.0)
                main.cut.set(1.0)
                main.request_seek(self._seek_target)
                self._seek_target = None
                self._seeking = main
                self._seek_since = time.monotonic()
            elif self._music.target != 0.0:
                self._music.go(0.0, int(s.seek_fade * SR), "lin")
            return
        if self._want_pause:
            if self._music.at_zero():
                self._frozen = True
            elif self._music.target != 0.0:
                self._music.go(0.0, int(max(self._pause_fade, s.min_ramp) * SR), "lin")
            return
        self._frozen = False
        if self._seeking is not None:
            if self._seeking is not main:
                self._seeking = None
            elif main.ready():
                self._seeking = None
                self._music.go(1.0, int(s.seek_fade * SR), "lin")
            elif time.monotonic() - self._seek_since > s.seek_timeout:
                # Watchdog: Decoder haengt beim Spulen/Neuoeffnen (Server weg) -> nicht ewig
                # stumm bleiben, sondern das Deck mit Fehler beenden (Controller springt weiter).
                log.warning("Deck %s: Seek haengt > %.0f s – beendet", main.id, s.seek_timeout)
                self._seeking = None
                self._emit("engine.error", deck=main.id,
                           message="Medium antwortet nicht (Spulen abgebrochen)", where="decoder")
                main.finish_reason = "error"
                self._music.set(1.0)
                if self._next is not None:
                    self._start_crossfade(0)        # wie bei Dekodierfehler: Nachfolger sofort
                else:
                    self._main = None
                    self._finish(main)
                    with self._lock:
                        if not self._cmds and self._main is None:
                            self._state = PlayState.STOPPED
            return
        if self._music.target != 1.0:
            self._music.go(1.0, int(max(self._resume_fade, s.min_ramp) * SR), "lin")

    def _check_transitions(self) -> None:
        s = self.settings
        main = self._main
        if main is None or self._frozen or self._seeking is not None or self._seek_target is not None:
            return
        rem = main.remaining()
        nxt = self._next
        xf_s = s.crossfade if nxt is None or nxt.crossfade is None else nxt.crossfade
        xf = int(xf_s * SR)
        # Vorlauf nach der Einstellung: der Nachfolger (und seine Laenge) steht dann noch nicht fest.
        if not main.ending_sent and rem is not None and rem <= int((s.crossfade + s.prepare_seconds) * SR):
            main.ending_sent = True
            self._emit("engine.track_ending", deck=main.id, ref=str(main.track.ref),
                       remaining=round(rem / SR, 3))
        if main.exhausted():
            if main.error:
                self._emit("engine.error", deck=main.id, message=main.error, where="decoder")
                main.finish_reason = "error"
            if nxt is not None:
                self._start_crossfade(0)
            else:
                self._main = None
                main.finish_reason = main.finish_reason if main.error else "eof"
                self._finish(main)
                with self._lock:
                    if not self._cmds and self._main is None:
                        self._state = PlayState.STOPPED
            return
        if nxt is None or rem is None:
            return
        if rem <= xf and (nxt.ready() or rem <= 0):
            length = xf if xf <= 0 else max(min(xf, rem), int(min(s.min_crossfade, xf_s) * SR))
            if nxt.duration > 0:
                length = min(length, int(nxt.duration * SR / 3))
            self._start_crossfade(max(0, length))

    def _start_crossfade(self, frames: int) -> None:
        new = self._next
        if new is None:
            return
        self._next = None
        if self._queued_id == new.id:
            self._queued_id = None
        old = self._main
        frames = max(frames, int(self.settings.min_ramp * SR))
        if self._seeking is not None:
            self._seeking = None
            self._music.go(1.0, int(self.settings.seek_fade * SR))
        if old is not None:
            if old.finish_reason != "error":
                old.finish_reason = "crossfade"
            old.env.go(0.0, frames, "eq")
            self._fading.append(old)
        new.env.set(0.0)
        new.env.go(1.0, frames, "eq")
        self._main = new
        self._started(new, frames / SR)

    def _started(self, deck: Deck, crossfade: float) -> None:
        self._emit("engine.track_started", deck=deck.id, ref=str(deck.track.ref),
                   title=deck.track.title, position=deck.start_frame / SR,
                   duration=deck.duration, crossfade=round(crossfade, 3))

    def _finish(self, deck: Deck) -> None:
        deck.close()
        self._emit("engine.track_finished", deck=deck.id, ref=str(deck.track.ref),
                   reason=deck.finish_reason, position=round(deck.pos / SR, 3))

    def _discard(self, deck: Deck) -> None:
        deck.close()      # nie gestartet -> kein Ereignis

    def _mix_block(self, n: int) -> None:
        self._update_transport()
        self._check_transitions()
        music = np.zeros((n, CHANNELS), dtype=np.float32)
        tmp = np.zeros((n, CHANNELS), dtype=np.float32)
        main = self._main
        tap_pos = main.pos / SR if main is not None else 0.0
        if not self._frozen:
            decks = list(self._fading)
            if main is not None and self._seeking is None:
                decks.insert(0, main)
            for d in decks:
                tmp.fill(0.0)
                got = d.read(n, tmp)
                # Lautheits-Gain weich nachfuehren (Stream-Schaetzung kommt spaeter)
                g0 = d.gain
                if abs(d.gain_target - g0) > 1e-4:
                    g1 = g0 + (d.gain_target - g0) * min(1.0, n / (SR * 1.0))
                    d.gain = g1
                    gain: np.ndarray | float = np.linspace(g0, g1, n, dtype=np.float32)
                else:
                    gain = d.gain
                lvl = d.env.take(n) * d.cut.take(n) * gain
                if got:
                    if isinstance(lvl, np.ndarray):
                        music += tmp * lvl[:, None]
                    else:
                        music += tmp * np.float32(lvl)
            # ausgeblendete/erschoepfte Decks entfernen
            keep = []
            for d in self._fading:
                if d.env.at_zero() or d.cut.at_zero() or d.exhausted():
                    if d.exhausted() and d.error:
                        self._emit("engine.error", deck=d.id, message=d.error, where="decoder")
                    self._finish(d)
                else:
                    keep.append(d)
            self._fading = keep
            mg = self._music.take(n)
            if isinstance(mg, np.ndarray):
                music *= mg[:, None]
            elif mg != 1.0:
                music *= np.float32(mg)
            if self._tap is not None and main is not None and self._seeking is None:
                try:
                    self._tap(music, tap_pos)
                except Exception:  # noqa: BLE001
                    if not self._tap_failed:
                        log.exception("PcmTap fehlgeschlagen")
                        self._tap_failed = True
        out = self._mix_voice(music, n)
        # Lautstaerke (geglaettet)
        v1 = self._volume / 100.0
        if abs(v1 - self._vol_cur) > 1e-5:
            out *= np.linspace(self._vol_cur, v1, n, dtype=np.float32)[:, None]
            self._vol_cur = v1
        elif v1 != 1.0:
            out *= np.float32(v1)
        marker = (self._main.id if self._main is not None else None,
                  self._main.pos if self._main is not None else 0)
        self._limit_and_write(out, marker)

    def _mix_voice(self, music: np.ndarray, n: int) -> np.ndarray:
        s = self.settings
        if self._voice is None and self._voices:
            clip, duck_db = self._voices.popleft()
            self._voice = clip
            self._voice_pcm = clip.pcm
            self._voice_i = 0
            music_on = self._main is not None and not self._frozen
            self._voice_delay = int(s.duck_attack * SR) if music_on and self._duck.value > 0.99 else 0
            self._duck.go(db_to_lin(duck_db), int(s.duck_attack * SR), "lin")
            self._emit("engine.voice_started", text=clip.text, kind=clip.kind,
                       duration=round(len(clip.pcm) / SR, 3))
        duck = self._duck.take(n)
        if isinstance(duck, np.ndarray):
            out = music * duck[:, None]
        else:
            out = music * np.float32(duck) if duck != 1.0 else music
        if self._voice is not None and self._voice_pcm is not None:
            off = min(self._voice_delay, n)
            self._voice_delay -= off
            if off < n:
                pcm = self._voice_pcm
                take = min(n - off, len(pcm) - self._voice_i)
                if take > 0:
                    seg = pcm[self._voice_i:self._voice_i + take]
                    g = self._voice_cut.take(take)
                    if isinstance(g, np.ndarray):
                        seg = seg * g[:, None]
                    elif g != 1.0:
                        seg = seg * np.float32(g)
                    out[off:off + take] += seg
                    self._voice_i += take
                if self._voice_i >= len(pcm) or (self._voice_cancel and self._voice_cut.at_zero()):
                    self._end_voice()
        return out

    def _limit_and_write(self, block: np.ndarray, marker: tuple[int | None, int]) -> None:
        """Limiter mit einem Block Vorschau + Soft-Clip, dann in den Ringpuffer."""
        prev, prev_marker = self._prev_block, self._prev_marker
        self._prev_block, self._prev_marker = block, marker
        if prev is None:
            return
        s = self.settings
        n = len(prev)
        peak = max(float(np.abs(prev).max(initial=0.0)), float(np.abs(block).max(initial=0.0)))
        need = 1.0 if peak <= s.limiter_ceiling else s.limiter_ceiling / peak
        g0 = self._lim_gain
        if need < g0:
            g1 = need
        else:
            coef = 1.0 - math.exp(-n / (SR * max(1e-3, s.limiter_release)))
            g1 = min(need, g0 + (1.0 - g0) * coef)
        if g0 != 1.0 or g1 != 1.0:
            prev = prev * np.linspace(g0, g1, n, dtype=np.float32)[:, None]
        self._lim_gain = g1
        prev = _soft_clip(prev)
        self._ring.write(prev)
        with self._mlock:
            self._markers.append((self._ring.w, prev_marker[0], prev_marker[1]))
            while len(self._markers) > 4096:
                self._markers.popleft()

    # ------------------------------------------------------------ Ereignisse
    def _emit(self, type_: str, **data) -> None:
        if self._events is None:
            return
        try:
            self._events(Event(type_, data))
        except Exception:  # noqa: BLE001
            log.exception("EventSink fehlgeschlagen (%s)", type_)


def _soft_clip(x: np.ndarray, knee: float = 0.9) -> np.ndarray:
    """Weiche Saettigung oberhalb von ``knee``; Ergebnis garantiert in (-1, 1)."""
    a = np.abs(x)
    if float(a.max(initial=0.0)) <= knee:
        return x
    over = a > knee
    y = x.copy()
    room = 1.0 - knee
    y[over] = np.sign(x[over]) * (knee + room * np.tanh((a[over] - knee) / room))
    return y


def _as_stereo(pcm: np.ndarray | None) -> np.ndarray | None:
    if pcm is None:
        return None
    arr = np.asarray(pcm, dtype=np.float32)
    if arr.ndim == 1:
        arr = np.repeat(arr[:, None], CHANNELS, axis=1)
    elif arr.ndim == 2 and arr.shape[1] == 1:
        arr = np.repeat(arr, CHANNELS, axis=1)
    elif arr.ndim == 2 and arr.shape[0] == CHANNELS and arr.shape[1] != CHANNELS:
        arr = arr.T
    if arr.ndim != 2 or arr.shape[1] != CHANNELS:
        log.warning("VoiceClip mit unerwarteter Form %s ignoriert", getattr(pcm, "shape", None))
        return None
    return np.ascontiguousarray(arr)


__all__ = ["Engine", "EngineSettings", "Deck", "RingBuffer", "Ramp", "MediaError"]
