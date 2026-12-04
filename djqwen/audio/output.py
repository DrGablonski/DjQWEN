"""Audio-Ausgaben: PortAudio (sounddevice) und NullOutput (Tests/Headless).

Eine Ausgabe ZIEHT Audio: sie ruft ``pull(out)`` auf, das ``out`` (frames, 2) float32
fuellt und die Zahl echt gelieferter Frames zurueckgibt (Rest = Stille).
Ein fehlendes oder abgestuerztes Audiogeraet darf nie zum Absturz fuehren: die
``SoundDeviceOutput`` faellt dann auf einen Echtzeit-Leerlauf zurueck (``ok = False``),
damit Position/Uebergaenge weiterlaufen und die UI den Fehler zeigen kann.
"""

from __future__ import annotations

import logging
import threading
import time
from typing import Callable, Protocol

import numpy as np

from djqwen.model import BLOCK_FRAMES, CHANNELS, SAMPLE_RATE

log = logging.getLogger(__name__)

Pull = Callable[[np.ndarray], int]


class AudioOutput(Protocol):
    """Schnittstelle einer Ausgabe."""
    #: True = zieht im Takt der Wanduhr (Unterlauf moeglich); False = so schnell wie moeglich
    realtime: bool
    #: Geraet gesund? (False = Fallback/kein Geraet)
    ok: bool
    #: zusaetzliche Latenz der Ausgabe in Sekunden (Geraetepuffer)
    latency: float

    def start(self, pull: Pull, on_error: Callable[[str], None] | None = None) -> None: ...
    def stop(self) -> None: ...


class NullOutput:
    """Ausgabe ohne Geraet.

    ``speed=1.0`` zieht in Echtzeit, ``speed=4.0`` viermal so schnell (Tests),
    ``speed=None`` so schnell wie moeglich (nur was der Ringpuffer hat – keine Stille-Luecken).
    ``record=True`` sammelt alle gezogenen Frames in ``recorded()`` (Tests).
    """

    def __init__(self, *, speed: float | None = 1.0, record: bool = False,
                 block: int = BLOCK_FRAMES, max_record_seconds: float = 600.0) -> None:
        self.speed = speed
        self.realtime = speed is not None
        self.ok = True
        self.latency = 0.0
        self.block = block
        self.record = record
        self._max_rec = int(max_record_seconds * SAMPLE_RATE)
        self._rec: list[np.ndarray] = []
        self._rec_frames = 0
        self._rec_lock = threading.Lock()
        self._thread: threading.Thread | None = None
        self._stop = threading.Event()
        self.pulled_frames = 0
        self.underruns = 0

    def start(self, pull: Pull, on_error: Callable[[str], None] | None = None) -> None:
        if self._thread is not None:
            return
        self._stop.clear()
        self._thread = threading.Thread(target=self._run, args=(pull,),
                                        name="djqwen-null-output", daemon=True)
        self._thread.start()

    def _run(self, pull: Pull) -> None:
        buf = np.zeros((self.block, CHANNELS), dtype=np.float32)
        period = self.block / SAMPLE_RATE / (self.speed or 1.0)
        next_t = time.monotonic()
        while not self._stop.is_set():
            try:
                n = pull(buf)
            except Exception:  # noqa: BLE001
                log.exception("pull() fehlgeschlagen")
                n = 0
            if self.realtime:
                if n < self.block:
                    self.underruns += 1
                self._keep(buf, self.block)
                self.pulled_frames += self.block
                next_t += period
                delay = next_t - time.monotonic()
                if delay > 0:
                    self._stop.wait(delay)
                elif delay < -0.5:          # weit hinterher (Debugger o.ae.): neu takten
                    next_t = time.monotonic()
            else:
                if n == 0:
                    self._stop.wait(0.0005)
                    continue
                self._keep(buf, n)
                self.pulled_frames += n

    def _keep(self, buf: np.ndarray, n: int) -> None:
        if not self.record:
            return
        with self._rec_lock:
            if self._rec_frames + n > self._max_rec:
                return
            self._rec.append(buf[:n].copy())
            self._rec_frames += n

    def recorded(self) -> np.ndarray:
        with self._rec_lock:
            if not self._rec:
                return np.zeros((0, CHANNELS), dtype=np.float32)
            return np.concatenate(self._rec)

    def clear_recording(self) -> None:
        with self._rec_lock:
            self._rec.clear()
            self._rec_frames = 0

    def stop(self) -> None:
        self._stop.set()
        t, self._thread = self._thread, None
        if t is not None:
            t.join(timeout=2.0)


class SoundDeviceOutput:
    """PortAudio-Ausgabe via sounddevice. Callback-Signatur ``(outdata, frames, time, status)``.

    Im Callback wird nur aus dem Ringpuffer kopiert (``pull``) – kein Dekodieren, keine Locks
    ausser denen von numpy/GIL. Faellt das Geraet aus (oder fehlt), laeuft eine
    Echtzeit-``NullOutput`` weiter und ``ok`` wird False.
    """

    realtime = True

    def __init__(self, device: int | str | None = None, *, latency: str | float = "high",
                 blocksize: int = BLOCK_FRAMES) -> None:
        self.device = device
        self.req_latency = latency
        self.blocksize = blocksize
        self.ok = False
        self.latency = 0.0
        self.error: str | None = None
        self.xruns = 0
        self._stream = None
        self._fallback: NullOutput | None = None
        self._pull: Pull | None = None
        self._on_error: Callable[[str], None] | None = None
        self._closing = False

    def start(self, pull: Pull, on_error: Callable[[str], None] | None = None) -> None:
        self._pull, self._on_error = pull, on_error
        self._closing = False
        try:
            import sounddevice as sd  # PortAudio fehlt -> OSError beim Import

            def callback(outdata, frames, time_info, status) -> None:  # noqa: ARG001
                if status:
                    self.xruns += 1
                pull(outdata)

            self._stream = sd.OutputStream(
                samplerate=SAMPLE_RATE, channels=CHANNELS, dtype="float32",
                blocksize=self.blocksize, latency=self.req_latency, device=self.device,
                callback=callback, finished_callback=self._finished)
            self._stream.start()
            self.latency = float(getattr(self._stream, "latency", 0.0) or 0.0)
            self.ok = True
            self.error = None
            log.info("Audio-Ausgabe aktiv (Latenz %.0f ms)", self.latency * 1000)
        except Exception as exc:  # noqa: BLE001 – kein Geraet/PortAudio: nie abstuerzen
            self._fail(f"Audiogeraet nicht verfuegbar: {exc}")

    def _finished(self) -> None:
        if not self._closing:
            # nicht im PortAudio-Thread aufraeumen (close() aus dem eigenen Callback blockiert)
            threading.Thread(target=self._fail, args=("Audiogeraet wurde getrennt",),
                             name="djqwen-audio-fail", daemon=True).start()

    def _fail(self, message: str) -> None:
        log.warning("%s – weiter ohne Ton", message)
        self.ok = False
        self.error = message
        stream, self._stream = self._stream, None
        if stream is not None:
            try:
                stream.close(ignore_errors=True)
            except Exception:  # noqa: BLE001
                log.debug("Audio-Stream nicht sauber geschlossen", exc_info=True)
        if self._fallback is None and self._pull is not None:
            self._fallback = NullOutput(speed=1.0)
            self._fallback.start(self._pull)
        if self._on_error is not None:
            try:
                self._on_error(message)
            except Exception:  # noqa: BLE001
                log.exception("on_error fehlgeschlagen")

    def stop(self) -> None:
        self._closing = True
        stream, self._stream = self._stream, None
        if stream is not None:
            try:
                stream.stop(ignore_errors=True)
                stream.close(ignore_errors=True)
            except Exception:  # noqa: BLE001
                log.debug("Stream schliessen", exc_info=True)
        if self._fallback is not None:
            self._fallback.stop()
            self._fallback = None
