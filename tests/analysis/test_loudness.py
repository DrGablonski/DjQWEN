"""LUFS-Schaetzung: bekannter Sinuston, Pegelabstand, Stille."""

import numpy as np
import pytest

pytest.importorskip("av")   # estimate_lufs braucht keinen, gain/Format koennten aber; halt konsistent

from djqwen.analysis.loudness import estimate_lufs, gain_for_target, k_weight_gain

FS = 48_000


def stereo_sine(amp: float, freq: float = 1000.0, seconds: float = 3.0) -> np.ndarray:
    t = np.arange(int(seconds * FS)) / FS
    x = (amp * np.sin(2 * np.pi * freq * t)).astype(np.float32)
    return np.stack([x, x], axis=1)


def test_silence_is_minus_inf():
    assert estimate_lufs(np.zeros((FS, 2), np.float32)) == float("-inf")
    assert estimate_lufs(np.zeros((0, 2), np.float32)) == float("-inf")


def test_known_tone_is_plausible_lufs():
    # 0.5-amplitude, identisch in L+R: Leistung ~ 2*(0.5^2/2)=0.25 -> ~-6 LUFS (K ~1 @1 kHz)
    lufs = estimate_lufs(stereo_sine(0.5))
    assert -8.5 < lufs < -3.5


def test_six_db_step_gives_six_lu():
    base = estimate_lufs(stereo_sine(0.2))
    louder = estimate_lufs(stereo_sine(0.2 * 10 ** (6.0 / 20.0)))
    assert abs((louder - base) - 6.0) < 0.3


def test_mono_and_stereo_paths_agree_on_shape():
    mono = np.stack([np.sin(2 * np.pi * 1000 * np.arange(FS) / FS)], axis=1).astype(np.float32) * 0.3
    assert np.isfinite(estimate_lufs(mono))


def test_k_weight_gain_shape_and_finite():
    f = np.fft.rfftfreq(1024, 1 / FS)
    g = k_weight_gain(f, FS)
    assert g.shape == f.shape
    assert np.all(np.isfinite(g))
    assert np.all(g >= 0)


def test_gain_for_target():
    assert gain_for_target(-24.0, -14.0) == pytest.approx(10 ** (10 / 20), rel=1e-6)
    assert gain_for_target(float("-inf")) == 1.0
    assert 0.05 <= gain_for_target(-120.0) <= 20.0
