"""Lokale Audioausgabe: die Blöcke des Hubs direkt auf die Mac-Lautsprecher.

DjQwen spielt nicht mehr in einen WebRTC-Call, sondern an ein Ausgabegerät.
LocalOutput meldet sich wie ein früherer Peer als ganz normaler Sink am Hub an
(der Mix-Loop bleibt unverändert) und holt dessen Blöcke im Callback von
sounddevice ab: 20-ms-Blöcke der Form (1, n*2) int16 werden auf die
(frames, 2)-Puffer der Soundkarte umgeschnitten. Ist kein Block da oder einer
undurchsichtig, kommt Stille – die Ausgabe wartet nie auf den Mixer und der
Mixer nie auf die Ausgabe (Hub-Puffer verwerfen ohnehin alte Blöcke).
"""

from __future__ import annotations

import logging
from typing import Any, Callable

import numpy as np
import sounddevice as sd

from .config import Config
from .hub import Hub, Sink

log = logging.getLogger(__name__)

SAMPLE_RATE = 48000
CHANNELS = 2

StreamFactory = Callable[..., Any]  # Signatur wie sounddevice.OutputStream


def _as_stereo_frames(block: Any) -> np.ndarray | None:
    """Mix-Block (1, n*2) -> (n, 2) int16; undurchsichtige Puffer ergeben None (= Stille)."""
    if block is None:
        return None
    try:
        arr = np.asarray(block)
        flat = arr.reshape(-1)
        if flat.size == 0 or flat.size % CHANNELS != 0:
            return None
        if arr.dtype == np.int16:
            data = flat
        elif arr.dtype.kind == "f":     # schwimmender Pegel: -1..1 (oder Peak) auf int16 skalieren
            peak = float(np.abs(flat).max()) or 1.0
            scale = 32767.0 if peak <= 1.0 else 32767.0 / peak
            data = np.clip(flat.astype(np.float32) * scale, -32768, 32767).astype(np.int16)
        else:
            return None                 # mit dem Rest koennen wir nichts anfangen
        return data.reshape(-1, CHANNELS)
    except Exception:  # noqa: BLE001 – undurchsichtiger Puffer darf nie die Ausgabe zerlegen
        return None


class LocalOutput:
    """Hub-Sink -> sounddevice-Ausgabestream (48 kHz, stereo, int16).

    Der PortAudio-Callback laeuft in einem eigenen Thread; er zieht dort nur
    fertig gemischte Blöcke aus dem Sink (deque-popleft ist unter der GIL
    atomisch) und fuellt damit `outdata` auf – ohne Sperre, ohne Blockieren.

    `stream_factory` (Signatur wie sounddevice.OutputStream) ist fuer Tests da:
    dort ersetzt ein Fake den echten Stream, damit kein Audio-Gerät nötig ist.
    """

    def __init__(self, hub: Hub, cfg: Config | None = None, *,
                 device: str | int | None = None,
                 stream_factory: StreamFactory | None = None) -> None:
        self.hub = hub
        self.device = self._resolve_device(device, cfg)
        self._factory = stream_factory or sd.OutputStream
        self._sink: Sink | None = None
        self._stream: Any = None
        self._rest: np.ndarray | None = None   # Rest eines Blocks, (n, 2) int16
        self._rest_off = 0
        # Statistik (nur der Callback-Zaehler laeuft im Audio-Thread)
        self.blocks_written = 0
        self.silence_frames = 0
        self.callbacks = 0
        self.xruns = 0
        self.last_error = ""

    @staticmethod
    def _resolve_device(device: str | int | None, cfg: Config | None) -> str | int | None:
        """Geräteauswahl: explizites Ziel, sonst cfg.audio_device, leer = System-Standard."""
        if device not in (None, ""):
            return device
        name = str(getattr(cfg, "audio_device", "") or "")
        return name or None

    # ------------------------------------------------------------- start/stop
    @property
    def running(self) -> bool:
        return self._stream is not None

    def start(self) -> None:
        """Meldet den Sink an und oeffnet den Ausgabestream; Fehler werden aufgeraeumt."""
        if self._stream is not None:
            return
        sink = self.hub.new_sink()
        try:
            stream = self._factory(
                samplerate=SAMPLE_RATE, channels=CHANNELS, dtype="int16",
                device=self.device, callback=self._callback)
            stream.start()
        except Exception as exc:  # noqa: BLE001 – Geraet fehlt, belegt oder unvertraeglich
            self.hub.drop_sink(sink)
            self.last_error = str(exc)
            log.error("Audioausgabe nicht moeglich: %s", exc)
            raise RuntimeError(f"Audioausgabe nicht moeglich: {exc}") from exc
        self._sink = sink
        self._stream = stream
        self._rest, self._rest_off = None, 0
        log.info("Audioausgabe gestartet (Geraet=%s, %d Hz, %d Kanael)",
                 self.device or "System-Standard", SAMPLE_RATE, CHANNELS)

    def stop(self) -> None:
        """Stream anhalten/schliessen und Sink abmelden; mehrfaches Aufrufen ist okay."""
        stream, self._stream = self._stream, None
        sink, self._sink = self._sink, None
        if stream is not None:
            try:
                stream.stop()
            except Exception:  # noqa: BLE001 – schon beendet
                log.debug("Ausgabestream schon gestoppt", exc_info=True)
            try:
                stream.close()
            except Exception:  # noqa: BLE001 – schon geschlossen
                log.debug("Ausgabestream schon geschlossen", exc_info=True)
        if sink is not None:
            self.hub.drop_sink(sink)
        self._rest, self._rest_off = None, 0

    def __enter__(self) -> "LocalOutput":
        self.start()
        return self

    def __exit__(self, *exc_info) -> None:
        self.stop()

    # ---------------------------------------------------------------- callback
    def _callback(self, indata, outdata, frames: int, time_info, status) -> None:
        """PortAudio-Callback: fuellt outdata (frames, 2) int16 aus dem Sink-Puffer.

        `frames` ist die von der Soundkarte gewuenschte Menge (nicht unbedingt 960):
        20-ms-Blöcke werden bei kleineren Abfragen uebrig gesplittet und bei
        groesseren aus mehreren Blöcken zusammengefuellt.
        """
        self.callbacks += 1
        if status:
            self.xruns += 1     # Ueber-/Unterlauf der Soundkarte
        pos = 0
        while pos < frames:
            if self._rest is None or self._rest_off >= self._rest.shape[0]:
                self._refill()
            if self._rest is None:
                outdata[pos:] = 0     # nichts (mehr) im Puffer: Stille, nie blockieren
                self.silence_frames += frames - pos
                break
            take = min(frames - pos, self._rest.shape[0] - self._rest_off)
            outdata[pos:pos + take] = self._rest[self._rest_off:self._rest_off + take]
            self._rest_off += take
            pos += take

    def _refill(self) -> None:
        """Naechsten 20-ms-Block aus dem Sink holen; undurchsichtige Puffer zaehlen als Stille."""
        self._rest, self._rest_off = None, 0
        block = self._sink.take_audio() if self._sink is not None else None
        frames_block = _as_stereo_frames(block)
        if frames_block is None:
            return
        self._rest = frames_block
        self.blocks_written += 1

    # ------------------------------------------------------------------ stats
    @property
    def latency(self) -> float:
        """Von der Soundkarte gemeldete Ausgabe-Latenz in Sekunden (0 = unbekannt)."""
        try:
            return float(self._stream.latency) if self._stream is not None else 0.0
        except Exception:  # noqa: BLE001
            return 0.0

    def stats(self) -> dict:
        """Latenz- und XRun-Statistik der Ausgabe (Diagnose im Dashboard)."""
        buffered = self._sink.buffered_audio_seconds() if self._sink is not None else 0.0
        return {
            "running": self.running,
            "device": self.device or "System-Standard",
            "blocks": self.blocks_written,
            "seconds": self.blocks_written * 0.02,
            "silence_seconds": self.silence_frames / SAMPLE_RATE,
            "callbacks": self.callbacks,
            "xruns": self.xruns,
            "latency": self.latency,
            "buffered": buffered,
            "last_error": self.last_error,
        }
