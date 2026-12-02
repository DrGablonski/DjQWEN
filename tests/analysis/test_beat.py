"""BeatAnalyzer: BPM/Phase/Energie aus einer kuenstlichen Click-Track."""

import numpy as np
import pytest

from djqwen.analysis.beat import BeatAnalyzer, _fold_bpm, _tempo

FS = 48_000
BLOCK = int(0.02 * FS)   # 20 ms, wie die Engine tippt


def click_track(bpm: float, seconds: float = 20.0) -> np.ndarray:
    """Viertel-Schlaege (4-on-the-floor) als kurzer Bass-Klick, Stereo float32."""
    n = int(seconds * FS)
    mono = np.zeros(n, np.float32)
    beats = int(seconds * bpm / 60.0)
    for i in range(beats):
        s = int(i * 60.0 / bpm * FS)
        k = int(0.02 * FS)
        if s + k > n:
            break
        t = np.arange(k) / FS
        mono[s:s + k] += np.sin(2 * np.pi * 60 * t) * np.exp(-t * 180) * 0.9
    return np.stack([mono, mono], axis=1)


def pump(tap: BeatAnalyzer, stereo: np.ndarray) -> dict:
    ev = {}
    for start in range(0, stereo.shape[0], BLOCK):
        tap(stereo[start:start + BLOCK], start / FS)
        ev = tap.event()
    return ev


@pytest.mark.parametrize("bpm", [100.0, 120.0, 128.0])
def test_beat_estimates_known_bpm(bpm):
    tap = BeatAnalyzer()
    ev = pump(tap, click_track(bpm))
    assert abs(ev["bpm"] - bpm) <= 2.0, ev
    assert set(ev) == {"bpm", "phase", "energy", "drop"}
    assert 0.0 <= ev["phase"] < 1.0
    assert 0.0 <= ev["energy"] <= 1.0
    assert isinstance(ev["drop"], bool)


def test_beat_phase_is_callable_as_pcm_tap():
    # ein einzelner Aufruf reicht, nicht abzustuerzen (PcmTap-Vertrag)
    tap = BeatAnalyzer()
    tap(np.zeros((BLOCK, 2), np.float32), 0.0)
    ev = tap.event()
    assert ev["bpm"] == 0.0 or ev["bpm"] > 0     # nichts kaputt
    assert 0.0 <= ev["phase"] < 1.0


def test_beat_new_song_resets_phase():
    tap = BeatAnalyzer()
    pump(tap, click_track(120.0, seconds=12.0))
    mid = tap.event()["phase"]
    tap.new_song(0.0)
    # nach Reset naechster Block startet die Phase wieder niedrig
    tap(np.ones((BLOCK, 2), np.float32) * 0.1, 0.0)
    ev = tap.event()
    assert ev["phase"] <= max(mid, 0.5)


def test_beat_backward_position_restarts():
    tap = BeatAnalyzer()
    pump(tap, click_track(120.0, seconds=10.0))
    # Sprung zurueck = neuer Song: keine Exception, Phase wieder klein
    tap(np.ones((BLOCK, 2), np.float32) * 0.1, 0.0)
    assert tap.event()["phase"] < 0.5


def test_fold_bpm_octaves():
    assert _fold_bpm(3000.0) <= 180.0
    assert 70.0 <= _fold_bpm(30.0) <= 180.0
    assert _fold_bpm(0.0) == 0.0


def test_tempo_helper_from_gaps():
    gaps = [0.5] * 12
    assert abs(_tempo(gaps) - 120.0) < 0.01
    assert _tempo([]) == 0.0
