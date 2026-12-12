"""Dekodieren mit PyAV: beliebige Datei/URL -> PCM 48 kHz Stereo float32.

Der Decoder liefert kleine Haeppchen in der Form ``(frames, 2)`` und kennt jederzeit
die Song-Position (gezaehlte Samples, nicht Wanduhr). Nach einem Seek werden die
Samples vor dem Ziel verworfen, damit die Position sample-genau stimmt.

Ausserdem: Stille-Erkennung (Anfang/Ende) und eine schnelle Lautheits-Schaetzung
(K-gewichtet, gegatet – angelehnt an ITU-R BS.1770, per FFT statt IIR-Filter).
Ein Decoder-Objekt ist NICHT thread-sicher; die Engine benutzt jeden Decoder nur
aus genau einem Thread.
"""

from __future__ import annotations

import logging
import math

import av
import numpy as np

from djqwen.model import CHANNELS, SAMPLE_RATE, MediaError
from djqwen.redact import redact

log = logging.getLogger(__name__)

# PyAV-Fehlerklassen (Namen schwanken zwischen Versionen)
_AV_ERRORS: tuple[type[BaseException], ...] = tuple(
    c for c in (getattr(av, "FFmpegError", None),
                getattr(getattr(av, "error", None), "FFmpegError", None))
    if isinstance(c, type)
) or (Exception,)
_INVALID_DATA = getattr(getattr(av, "error", None), "InvalidDataError", None)

_EMPTY = np.zeros((0, CHANNELS), dtype=np.float32)


def db_to_lin(db: float) -> float:
    return float(10.0 ** (db / 20.0))


def lin_to_db(lin: float) -> float:
    return 20.0 * math.log10(max(lin, 1e-12))


class Decoder:
    """Oeffnet eine Datei oder http(s)-URL und liefert PCM-Haeppchen.

    ``read()`` gibt ein Array ``(k, 2)`` float32 zurueck oder ``None`` am Ende.
    ``pos_frames`` ist die Song-Position des naechsten gelieferten Samples.
    """

    def __init__(self, location: str, *, open_timeout: float = 10.0,
                 read_timeout: float = 20.0, headers: dict[str, str] | None = None) -> None:
        self.location = location
        options: dict[str, str] = {}
        if location.startswith(("http://", "https://")):
            # Abgerissene Streams selbst wieder aufnehmen (Jellyfin/YouTube-Direktlinks)
            options = {"reconnect": "1", "reconnect_streamed": "1",
                       "reconnect_delay_max": "5"}
            if headers:
                # FFmpeg-http-Option: Koepfe als "Name: Wert\r\n"-Block (Auth statt Query)
                options["headers"] = "".join(f"{k}: {v}\r\n" for k, v in headers.items())
        self._options = options
        self._timeout = (open_timeout, read_timeout)
        try:
            self._container = av.open(location, options=options, timeout=self._timeout)
        except (*_AV_ERRORS, OSError, ValueError) as exc:
            raise MediaError(redact(f"Kann Medium nicht oeffnen: {exc}")) from exc
        if not self._container.streams.audio:
            self._container.close()
            raise MediaError("Das Medium enthaelt keinen Audiotrack.")
        self._stream = self._container.streams.audio[0]
        self.duration = self._probe_duration()
        self._resampler = self._new_resampler()
        self._packets = None
        self._target: int | None = None     # nach Seek: alles davor verwerfen
        self._time_known = True             # Position nach Seek schon an echtem Zeitstempel ausgerichtet?
        self.pos_frames = 0
        self.bad_packets = 0
        self._eof = False

    # ------------------------------------------------------------------ Infos
    def _probe_duration(self) -> float:
        c, s = self._container, self._stream
        if c.duration:
            return c.duration / 1_000_000
        if s.duration and s.time_base:
            return float(s.duration * s.time_base)
        return 0.0

    @staticmethod
    def _new_resampler() -> av.AudioResampler:
        return av.AudioResampler(format="flt", layout="stereo", rate=SAMPLE_RATE)

    @property
    def position(self) -> float:
        return self.pos_frames / SAMPLE_RATE

    # ------------------------------------------------------------------ Lesen
    def seek(self, seconds: float) -> None:
        """Springt auf ``seconds``. Exakt: Samples vor dem Ziel werden verworfen."""
        seconds = max(0.0, float(seconds))
        target = int(round(seconds * SAMPLE_RATE))
        try:
            self._container.seek(int(seconds * 1_000_000), backward=True, any_frame=False)
        except (*_AV_ERRORS, ValueError) as exc:
            # Nicht spulbar (z.B. Live-Stream) -> neu oeffnen und vorlesen
            log.debug("Seek nicht moeglich (%s), oeffne neu", exc)
            self._reopen()
        self._resampler = self._new_resampler()
        self._packets = None
        self._eof = False
        self._target = target
        self._time_known = False
        self.pos_frames = target   # vorlaeufig; wird am ersten Zeitstempel ausgerichtet

    def _reopen(self) -> None:
        try:
            self._container.close()
        except Exception:  # noqa: BLE001
            log.debug("Container beim Neu-Oeffnen nicht schliessbar", exc_info=True)
        # gleiche Optionen/Timeouts wie beim ersten Oeffnen (Auth-Koepfe, kein ewiges Haengen)
        try:
            self._container = av.open(self.location, options=self._options,
                                      timeout=self._timeout)
        except (*_AV_ERRORS, OSError, ValueError) as exc:
            raise MediaError(redact(f"Kann Medium nicht erneut oeffnen: {exc}")) from exc
        self._stream = self._container.streams.audio[0]
        self.pos_frames = 0
        self._time_known = True

    def read(self) -> np.ndarray | None:
        """Naechstes PCM-Haeppchen (k, 2) float32, ``None`` am Ende."""
        while True:
            if self._eof:
                return None
            if self._packets is None:
                self._packets = self._container.demux(self._stream)
            try:
                packet = next(self._packets)
            except StopIteration:
                packet = None
            except (*_AV_ERRORS,) as exc:
                if _INVALID_DATA is not None and isinstance(exc, _INVALID_DATA):
                    self.bad_packets += 1
                    if self.bad_packets > 200:
                        raise MediaError(redact(f"Zu viele defekte Pakete: {exc}")) from exc
                    continue
                raise MediaError(redact(f"Lesefehler: {exc}")) from exc
            if packet is None or packet.size == 0 and packet.dts is None:
                # Ende: Decoder und Resampler leeren
                frames = self._safe_decode(None)
                outs = []
                for fr in frames:
                    outs.extend(self._resampler.resample(fr))
                outs.extend(self._resampler.resample(None))
                self._eof = True
                arr = self._collect(outs, None)
                return arr if arr is not None and len(arr) else None
            frames = self._safe_decode(packet)
            outs = []
            first_time = None
            for fr in frames:
                if first_time is None and fr.time is not None:
                    first_time = float(fr.time)
                outs.extend(self._resampler.resample(fr))
            arr = self._collect(outs, first_time)
            if arr is not None and len(arr):
                return arr

    def _safe_decode(self, packet):
        try:
            if packet is None:
                return self._stream.codec_context.decode(None)
            return packet.decode()
        except (*_AV_ERRORS, ValueError) as exc:
            if _INVALID_DATA is not None and isinstance(exc, _INVALID_DATA):
                self.bad_packets += 1
                if self.bad_packets > 200:
                    raise MediaError("Zu viele defekte Audiopakete") from exc
                return []
            if packet is None:
                return []
            raise MediaError(redact(f"Dekodierfehler: {exc}")) from exc

    def _collect(self, outs, first_time: float | None) -> np.ndarray | None:
        if not outs:
            return None
        parts = [o.to_ndarray().reshape(-1, CHANNELS) for o in outs]
        arr = parts[0] if len(parts) == 1 else np.concatenate(parts)
        arr = np.ascontiguousarray(arr, dtype=np.float32)
        if not self._time_known:
            # Erster Block nach einem Seek: am echten Zeitstempel ausrichten
            if first_time is not None:
                self.pos_frames = int(round(first_time * SAMPLE_RATE))
            self._time_known = True
        start = self.pos_frames
        self.pos_frames += len(arr)
        if self._target is not None:
            if self.pos_frames <= self._target:
                return _EMPTY
            if start < self._target:
                arr = arr[self._target - start:]
            self._target = None
        return arr

    def close(self) -> None:
        try:
            self._container.close()
        except Exception:  # noqa: BLE001
            log.debug("Container schon geschlossen", exc_info=True)


# --------------------------------------------------------------------------- Stille
def first_loud_frame(pcm: np.ndarray, threshold: float, window: int = 240) -> int | None:
    """Index des ersten Fensters, dessen Spitze ueber ``threshold`` liegt (None = alles still)."""
    if len(pcm) == 0:
        return None
    peaks = np.abs(pcm).max(axis=1)
    loud = np.flatnonzero(peaks > threshold)
    if loud.size == 0:
        return None
    return max(0, int(loud[0]) - window // 4)


def last_loud_frame(pcm: np.ndarray, threshold: float) -> int | None:
    """Index direkt NACH dem letzten lauten Sample (None = alles still)."""
    if len(pcm) == 0:
        return None
    peaks = np.abs(pcm).max(axis=1)
    loud = np.flatnonzero(peaks > threshold)
    if loud.size == 0:
        return None
    return int(loud[-1]) + 1


# --------------------------------------------------------------------------- Lautheit
def _k_weight_power(n: int) -> np.ndarray:
    """|H(f)|^2 der K-Gewichtung (BS.1770 Pre-Filter + RLB) fuer rfft-Bins einer Laenge n."""
    # Koeffizienten fuer 48 kHz aus BS.1770-4
    b1 = np.array([1.53512485958697, -2.69169618940638, 1.19839281085285])
    a1 = np.array([1.0, -1.69065929318241, 0.73248077421585])
    b2 = np.array([1.0, -2.0, 1.0])
    a2 = np.array([1.0, -1.99004745483398, 0.99007225036621])
    w = 2 * np.pi * np.fft.rfftfreq(n, 1.0 / SAMPLE_RATE) / SAMPLE_RATE
    z = np.exp(-1j * w)
    zz = np.stack([np.ones_like(z), z, z * z])

    def resp(b, a):
        return (b @ zz) / (a @ zz)

    return np.abs(resp(b1, a1) * resp(b2, a2)) ** 2


_KW_CACHE: dict[int, np.ndarray] = {}


def estimate_lufs(pcm: np.ndarray) -> float | None:
    """Integrierte Lautheit (LUFS) eines PCM-Stuecks; None wenn zu kurz/still."""
    block = int(0.4 * SAMPLE_RATE)
    nblocks = len(pcm) // block
    if nblocks < 1:
        return None
    kw = _KW_CACHE.get(block)
    if kw is None:
        kw = _KW_CACHE[block] = _k_weight_power(block)
    data = pcm[: nblocks * block].reshape(nblocks, block, CHANNELS).astype(np.float64)
    spec = np.fft.rfft(data, axis=1)                        # (blocks, bins, ch)
    power = (np.abs(spec) ** 2) * kw[None, :, None]
    # Parseval fuer rfft: Mittelwert der Quadrate
    weights = np.full(kw.shape, 2.0)
    weights[0] = 1.0
    if block % 2 == 0:
        weights[-1] = 1.0
    ms = (power * weights[None, :, None]).sum(axis=1) / (block * block)   # (blocks, ch)
    z = ms.sum(axis=1)
    with np.errstate(divide="ignore"):
        lk = -0.691 + 10 * np.log10(np.maximum(z, 1e-20))
    gated = z[lk > -70.0]
    if gated.size == 0:
        return None
    rel = -0.691 + 10 * np.log10(gated.mean()) - 10.0
    gated2 = z[(lk > -70.0) & (lk > rel)]
    if gated2.size == 0:
        return None
    return float(-0.691 + 10 * np.log10(gated2.mean()))


def sample_lufs(location: str, duration: float, *, windows: int = 7,
                window_seconds: float = 3.0) -> float | None:
    """Schnelle Lautheits-Schaetzung einer (lokalen) Datei: einige Fenster verteilt ueber
    den Titel dekodieren statt alles. Fehler -> None (Engine nutzt dann 0 dB)."""
    try:
        dec = Decoder(location)
    except MediaError:
        return None
    try:
        dur = duration or dec.duration
        want = int(window_seconds * SAMPLE_RATE)
        parts: list[np.ndarray] = []
        if not dur or dur < windows * window_seconds * 1.5:
            # kurzer Titel: alles lesen (max. 60 s)
            limit = int(60 * SAMPLE_RATE)
            got = 0
            while got < limit:
                arr = dec.read()
                if arr is None:
                    break
                parts.append(arr)
                got += len(arr)
        else:
            for i in range(windows):
                start = dur * (0.1 + 0.8 * i / max(1, windows - 1)) - window_seconds / 2
                dec.seek(max(0.0, start))
                got = 0
                while got < want:
                    arr = dec.read()
                    if arr is None:
                        break
                    parts.append(arr[: want - got])
                    got += len(arr)
        if not parts:
            return None
        return estimate_lufs(np.concatenate(parts))
    except Exception:  # noqa: BLE001
        log.debug("Lautheits-Schaetzung fehlgeschlagen", exc_info=True)
        return None
    finally:
        dec.close()
