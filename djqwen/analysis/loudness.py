"""Schnelle Lautheits-Schaetzung (LUFS) fuer PCM – fuer Lautheitsangleichung (PLAN A7).

ITU-R BS.1770-K-Gewichtung (zwei Biquads) wird im Frequenzbereich auf jedes
Lautheits-Block (400 ms) angewendet – reines numpy, ohne scipy. Die Phase ist fuer
die Energie egal, es zaehlt nur der Amplitudenbetrag, deshalb genuegt die
Betragsgaenge ``|H(f)|``. Integrierte Lautheit = absolutes Gating (-70 LUFS) ueber die
Block-Leistung, gemittelt. Das ist eine Schaetzung (kein relatives Gating), aber fuer
ReplayGain-Angleichung ausreichend und billig genug fuer Import/Analyse.
"""

from __future__ import annotations

import math

import numpy as np

from ..model import SAMPLE_RATE

# K-Gewichtungs-Biquads (Koeffizienten fuer 48 kHz, ITU-R BS.1770-4 Anhang).
# Stufe 1: Hochpass-Aehnlicher RIAA-Teil; Stufe 2: HF-Anhebungs-Brickwall-Shelf.
_S1 = (1.535124855260131, -2.691696189406391, 1.198392812827120,
       -1.690659293182409, 0.732480774215851)
_S2 = (1.0, -2.0, 1.0, -1.990047454833944, 0.990072250366687)
_TARGET_LUFS_OFFSET = -0.691          # BS.1770 Kalibrierungs-Konstante
_GATE_LUFS = -70.0                     # absolute Gate-Schwelle
_BLOCK = 0.4                           # Sekunden pro Lautheits-Block


def _biquad_gain(coefs: tuple[float, float, float, float, float], freqs: np.ndarray,
                 fs: float) -> np.ndarray:
    """Betrag der Uebertragungsfunktion eines Biquads bei ``freqs`` (Hz)."""
    b0, b1, b2, a1, a2 = coefs
    w = 2.0 * math.pi * freqs / fs
    z = np.exp(-1j * w)                       # z^-1 auf der Einheitskreisskala
    num = b0 + b1 * z + b2 * z * z
    den = 1.0 + a1 * z + a2 * z * z
    return np.abs(num / den)


def k_weight_gain(freqs: np.ndarray, fs: float = SAMPLE_RATE) -> np.ndarray:
    """Lineare Betragsgaenge der K-Gewichtung (Kette beider Stufen)."""
    return _biquad_gain(_S1, freqs, fs) * _biquad_gain(_S2, freqs, fs)


def _k_weight_block(x: np.ndarray, fs: float) -> np.ndarray:
    """K-Gewichtung eines 1D-Samples durch Anhebung im Frequenzbereich."""
    if x.size < 2:
        return x
    spec = np.fft.rfft(x)
    freqs = np.fft.rfftfreq(x.size, d=1.0 / fs)
    spec = spec * k_weight_gain(freqs, fs)
    return np.fft.irfft(spec, n=x.size)


def _to_stereo(pcm) -> np.ndarray:
    a = np.asarray(pcm, dtype=np.float32)
    if a.ndim == 1:
        a = a.reshape(-1, 1)
    if a.shape[-1] not in (1, 2):
        a = a.reshape(a.shape[0], -1)[:, :2] if a.shape[0] else a
    return a


def estimate_lufs(pcm, sample_rate: float = SAMPLE_RATE) -> float:
    """Integrierte Lautheit in LUFS (Schaetzung). Stille -> ``-inf``.

    ``pcm``: float32 ``(frames, kanäle)`` (1 oder 2) oder flach (mono).
    """
    a = _to_stereo(pcm)
    if a.size == 0:
        return float("-inf")
    fs = float(sample_rate)
    block_len = max(1, int(_BLOCK * fs))
    n_channels = a.shape[1]
    block_powers: list[float] = []
    for start in range(0, a.shape[0], block_len):
        block = a[start: start + block_len]
        if block.shape[0] < block_len * 0.5:
            continue
        power = 0.0
        for ch in range(n_channels):
            weighted = _k_weight_block(np.ascontiguousarray(block[:, ch]), fs)
            power += float(np.mean(weighted * weighted))   # G_L = G_R = 1.0
        block_powers.append(power)
    if not block_powers:
        return float("-inf")
    kept = [p for p in block_powers
            if (_TARGET_LUFS_OFFSET + 10.0 * math.log10(p + 1e-300)) > _GATE_LUFS]
    if not kept:
        return float("-inf")
    mean_power = sum(kept) / len(kept)
    if mean_power <= 0.0:
        return float("-inf")
    return _TARGET_LUFS_OFFSET + 10.0 * math.log10(mean_power)


def gain_for_target(pcm_lufs: float, target_lufs: float = -14.0) -> float:
    """Linearer Verstarkungsfaktor, der ``pcm_lufs`` auf ``target_lufs`` hebt (begrenzt)."""
    if pcm_lufs == float("-inf") or math.isnan(pcm_lufs):
        return 1.0
    delta_db = target_lufs - pcm_lufs
    return float(np.clip(10.0 ** (delta_db / 20.0), 0.05, 20.0))
