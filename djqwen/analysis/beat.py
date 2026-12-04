"""Beat-Erkennung direkt aus dem Musik-PCM (Port von ``legacy/djqwen/baer.py:Beat``).

Ein ``BeatAnalyzer`` ist als ``PcmTap`` aufrufbar: ``tap(block, position)`` mit
``block`` = float32 ``(frames, 2)`` (kein int16, keine Skalierung) und ``position`` =
Song-Position in Sekunden. Intern läuft eine Wanduhr nicht mit – die Song-Position ist
die Uhr. Aus den Bloecken werden Bass-Lautheit, Kicks (Anstieg im Bassband), Tempo aus
Kick-Abstaenden, ein weich geglaettetes Song-Gefuehl (Energie/Bass/Hoehen) und Drops
(Lautheitssprung) abgeleitet. Eine gleichmaessig laufende Beat-Phase wird von erkannten
Kicks nur sanft nachgezogen (wie ``BeatClock``), damit nichts springt.

``event()`` liefert das §5-Event ``{"bpm", "phase" (0..1), "energy" (0..1), "drop"}``.
Alles reines numpy; pro Block (typisch 20 ms) faellt genau ein ``rfft(1024)`` an.
"""

from __future__ import annotations

import math
import threading

import numpy as np

from ..model import SAMPLE_RATE

WINDOW = 1024
HALF_TIME_ABOVE = 135.0   # schnelle Songs: Phase laeuft halbtags (fuehlt sich natuerlich an)
CALM_ENERGY = 0.35        # darunter gilt ein Song als ruhig
KICK_MIN_GAP = 0.28       # kuerzeste plausible Kick-Luecke (~214 BPM)
KICK_MAX_GAP = 0.90       # laengste plausible Kick-Luecke (~67 BPM)
_MIN_BPM, _MAX_BPM = 70.0, 180.0


def _fold_bpm(bpm: float) -> float:
    """Tempo in einen musikalischen Bereich (70..180) falten (Oktav-Fehler korrigieren)."""
    if bpm <= 0:
        return 0.0
    while bpm < _MIN_BPM:
        bpm *= 2.0
    while bpm > _MAX_BPM:
        bpm /= 2.0
    return bpm


def _tempo(gaps: list[float]) -> float:
    """BPM aus Kick-Abstaenden: Median, dann Mittelwert der Luecken nahe am Median."""
    if not gaps:
        return 0.0
    med = float(np.median(gaps))
    near = [g for g in gaps if abs(g - med) <= 0.08 * med] or [med]
    return 60.0 / (sum(near) / len(near))


def _to_mono(block) -> np.ndarray:
    a = np.asarray(block, dtype=np.float32)
    if a.ndim == 1:
        if a.size and a.size % 2 == 0:
            a = a.reshape(-1, 2)
        else:
            return a.reshape(-1)
    if a.ndim == 2 and a.shape[1] == 2:
        return a.mean(axis=1)
    return a.reshape(-1)


class BeatAnalyzer:
    """BPM/Phase/Energie/Drop aus Musik-PCM; als ``PcmTap`` aufrufbar (thread-sicher)."""

    def __init__(self, sample_rate: float = SAMPLE_RATE) -> None:
        self.sample_rate = float(sample_rate)
        self._lock = threading.Lock()
        self._window = np.hanning(WINDOW).astype(np.float32)
        self.reset()

    # ---- Lebenslauf / Reset ----------------------------------------------------
    def reset(self) -> None:
        with getattr(self, "_lock", threading.Lock()):
            self.kicks: list[float] = []
            self.drops: list[float] = []
            self._bass_avg = 0.0
            self._bass_peak = 1.0
            self._short = 0.0
            self._long = 0.0
            self._beat_pos = 0.0
            self._seen_kick = -1e9
            self._bpm = 0.0
            self._last_pos: float | None = None
            self._new_song(0.0)

    def new_song(self, at: float = 0.0) -> None:
        """Neuer Titel: Song-Werte zuruecksetzen, Phase neu starten."""
        with self._lock:
            self.kicks = []
            self.drops = []
            self._seen_kick = -1e9
            self._new_song(at)

    def _new_song(self, at: float) -> None:
        self._song_at = at
        self._song_last = at
        self._last_pos = at
        self._beat_pos = 0.0
        self._bpm = 0.0
        self._n = 0
        self._e_fast = self._e_slow = self._low = self._bright = 0.0
        self._song_energy = self._song_bass = self._song_bright = 0.0
        self._song_drops = 0
        self._bpms: list[float] = []

    # ---- PcmTap ----------------------------------------------------------------
    def __call__(self, block, position: float) -> None:
        self.feed(block, position)

    def feed(self, block, position: float) -> None:
        mono = _to_mono(block)
        if mono.size == 0:
            return
        pos = float(position)
        with self._lock:
            if self._last_pos is not None and pos + 1e-6 < self._last_pos:
                self._new_song(pos)             # Sprung zurueck = neuer Song
                self._seen_kick = -1e9
                self.kicks = []
                self.drops = []

            rms = float(np.sqrt(np.mean(mono * mono)))
            seg = np.zeros(WINDOW, np.float32)
            seg[: min(WINDOW, mono.size)] = mono[:WINDOW]
            spec = np.abs(np.fft.rfft(seg * self._window))
            bass = float(spec[1:4].sum())                     # ~47..190 Hz
            self._bass_peak = max(bass, self._bass_peak * 0.9995)
            level = bass / (self._bass_peak + 1e-9)
            total = float(spec[1:165].sum()) + 1e-9
            bright = float(spec[56:165].sum()) / total        # Hoehen-Anteil (Hi-Hats)

            # Kicks: Bass-Pegel deutlich ueber dem gleitenden Mittel, mit Mindestabstand
            last = self.kicks[-1] if self.kicks else -1e9
            if level > 0.35 and level > 1.45 * self._bass_avg and pos - last > KICK_MIN_GAP:
                self.kicks.append(pos)
                if len(self.kicks) > 24:
                    del self.kicks[0]
            self._bass_avg = 0.92 * self._bass_avg + 0.08 * level

            # Drops: plotzlicher Lautheitssprung, nicht am Songanfang
            self._short = 0.98 * self._short + 0.02 * rms
            self._long = 0.9975 * self._long + 0.0025 * rms
            last_drop = self.drops[-1] if self.drops else -1e9
            settled = pos - self._song_at > 8 or self._song_at == 0
            if (self._short > 1.45 * self._long and self._short > 0.06
                    and pos - last_drop > 10 and settled):
                self.drops.append(pos)
                if len(self.drops) > 8:
                    del self.drops[0]
                if pos >= self._song_at:
                    self._song_drops += 1

            if pos >= self._song_at and rms > 0.01:
                self._vibe_feed(pos, min(1.0, rms * 4.0), level, bright)

            self._advance_phase(pos)
            self._last_pos = pos

    # ---- Song-Gefuehl ----------------------------------------------------------
    def _vibe_feed(self, at: float, loud: float, low: float, bright: float) -> None:
        dt = max(0.005, min(0.1, at - self._song_last))
        self._song_last = at
        first = self._n == 0

        def ema(old: float, new: float, tau: float) -> float:
            return old + (new - old) * (1 - math.exp(-dt / tau))

        self._e_fast = loud if first else ema(self._e_fast, loud, 1.5)
        self._e_slow = loud if first else ema(self._e_slow, loud, 8.0)
        self._low = low if first else ema(self._low, low, 2.0)
        self._bright = bright if first else ema(self._bright, bright, 3.0)
        n = self._n + 1
        self._n = n
        self._song_energy += (loud - self._song_energy) / n
        self._song_bass += (low - self._song_bass) / n
        self._song_bright += (bright - self._song_bright) / n
        if n % 250 == 0:
            m = self._current_gap_bpm()
            if m:
                self._bpms.append(m)

    def _gaps(self) -> list[float]:
        ks = self.kicks
        return [b - a for a, b in zip(ks, ks[1:], strict=False) if KICK_MIN_GAP <= b - a <= KICK_MAX_GAP]

    def _current_gap_bpm(self) -> float:
        """Gefaltetes Tempo aus den letzten Kick-Luecken (0, wenn zu wenig Belege)."""
        gaps = self._gaps()
        if len(gaps) < 6:
            return 0.0
        return _fold_bpm(_tempo(gaps[-12:]))

    # ---- Beat-Phase (Port von BeatClock) ---------------------------------------
    def _advance_phase(self, pos: float) -> None:
        dt = 0.0 if self._last_pos is None else max(0.0, min(0.25, pos - self._last_pos))
        measured = self._current_gap_bpm()
        if measured:
            self._bpm = measured if self._bpm <= 0 else self._bpm + (measured - self._bpm) * 0.1
        bpm = self._bpm
        if bpm <= 0:
            return
        self._beat_pos += dt * bpm / 60.0
        grid = 0.5 if bpm > HALF_TIME_ABOVE else 1.0
        for k in self.kicks:
            if k <= self._seen_kick:
                continue
            self._seen_kick = k
            at_k = self._beat_pos - (pos - k) * bpm / 60.0
            err = round(at_k / grid) * grid - at_k
            self._beat_pos += 0.2 * err

    # ---- Oeffentliche Ergebnisse ----------------------------------------------
    def event(self) -> dict:
        """§5-Beat-Event: ``{"bpm", "phase" (0..1), "energy" (0..1), "drop"}``."""
        with self._lock:
            bpm = round(self._bpm, 1) if self._bpm > 0 else 0.0
            phase = self._beat_pos % 1.0
            energy = float(np.clip(self._e_fast, 0.0, 1.0))
            last_drop = self.drops[-1] if self.drops else None
            drop = last_drop is not None and self._song_last - last_drop < 6.0
        return {"bpm": bpm, "phase": phase, "energy": energy, "drop": bool(drop)}

    def song_summary(self) -> dict:
        """Song-Zusammenfassung fuer die Moderation (Stimmung/Rueckblick)."""
        with self._lock:
            bpms = sorted(self._bpms)
            return {
                "seconds": self._n * 0.02,
                "energy": self._song_energy,
                "bass": self._song_bass,
                "bright": self._song_bright,
                "drops": self._song_drops,
                "bpm": bpms[len(bpms) // 2] if bpms else 0.0,
                "section": self._section(),
            }

    def _section(self) -> str:
        if self.drops and self._song_last - self.drops[-1] < 6.0:
            return "drop"
        if self._n < 250:
            return "calm" if self._e_fast < CALM_ENERGY else "groove"
        if self._n * 0.02 > 20 and self._song_bass > 0.2 and self._low < 0.45 * self._song_bass:
            return "break"
        if self._e_fast > 1.12 * self._e_slow and self._low < 0.85 * self._song_bass:
            return "build"
        if self._e_slow < CALM_ENERGY:
            return "calm"
        return "groove"


__all__ = ["BeatAnalyzer", "_tempo", "_fold_bpm"]
