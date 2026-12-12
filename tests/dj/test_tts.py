"""PiperTts: Textvorverarbeitung + Backend-Kette (Modul -> Binary -> None), nie Exception."""

import numpy as np
import pytest

pytest.importorskip("av")   # _to_stereo48k_f32 braucht PyAV

from djqwen.model import VoiceClip
from djqwen.dj import tts as tts_mod
from djqwen.dj.tts import PiperTts, TtsSettings, spoken_text


# --------------------------------------------------------------- Textvorverarbeitung
def test_spoken_text_strips_video_noise():
    assert spoken_text("Du Hast (Official Video) [Lyrics]") == "Du Hast"
    assert spoken_text("Song [Remastered]") == "Song"


def test_spoken_text_applies_say_as():
    assert "DJ Kwen" in spoken_text("Willkommen bei DjQwen")
    assert spoken_text("feat. Rammstein").startswith("feat Rammstein")


def test_spoken_text_numbers_to_words():
    assert spoken_text("128 BPM") == "einhundertachtundzwanzig BPM"


def test_zahl_wort_band():
    assert tts_mod._zahl_wort(0) == "null"
    assert tts_mod._zahl_wort(7) == "sieben"
    assert tts_mod._zahl_wort(20) == "zwanzig"
    assert tts_mod._zahl_wort(42) == "zweiundvierzig"
    assert tts_mod._zahl_wort(100) == "einhundert"


def test_numbers_not_touch_clock_or_versions():
    # Uhrzeiten/Versionsnummern bleiben heil (nur stehende Ganzzahlen 0..999)
    assert spoken_text("2024 12:30 v1.2") == "2024 12:30 v1.2"


# ---------------------------------------------------------------------- Veruegbarkeit
def test_unavailable_without_voice(tmp_path):
    t = PiperTts(TtsSettings(voice_path=str(tmp_path / "fehlt.onnx")))
    assert not t.available
    assert t.synth("irgendwas") is None


def test_unavailable_no_backend(monkeypatch, tmp_path):
    voice = tmp_path / "de.onnx"
    voice.write_bytes(b"")
    monkeypatch.setattr(tts_mod, "_has_piper_module", lambda: False)
    monkeypatch.setattr(tts_mod.shutil, "which", lambda *_: None)
    t = PiperTts(TtsSettings(voice_path=str(voice)))
    assert not t.available
    assert t.synth("hallo") is None


# ------------------------------------------------------------------- Mock-Backends
@pytest.fixture
def voice_file(tmp_path):
    p = tmp_path / "de_DE-test.onnx"
    p.write_bytes(b"")
    return str(p)


def _make(monkeypatch, voice_file, *, module=None, binary=None):
    monkeypatch.setattr(tts_mod, "_has_piper_module", lambda: module is not None)
    monkeypatch.setattr(tts_mod.shutil, "which", lambda *_: "/bin/piper")
    t = PiperTts(TtsSettings(voice_path=voice_file, cache_size=4, lead_in=0.01, tail=0.01))
    assert t.available
    calls = {"module": 0, "binary": 0}

    def mod(text):
        calls["module"] += 1
        return module(text) if module else None

    def binn(text):
        calls["binary"] += 1
        if binary is None:
            return None
        return binary(text)

    monkeypatch.setattr(t, "_synth_module", mod)
    monkeypatch.setattr(t, "_synth_binary", binn)
    return t, calls


def _mono(rate=22050, seconds=0.2):
    return (np.zeros(int(rate * seconds), np.int16), rate)


def test_binary_backend_produces_stereo48k(monkeypatch, voice_file):
    t, calls = _make(monkeypatch, voice_file, binary=lambda text: _mono())
    clip = t.synth("Hallo Welt")
    assert isinstance(clip, VoiceClip)
    assert clip.kind == "transition"
    assert clip.pcm.dtype == np.float32
    assert clip.pcm.ndim == 2 and clip.pcm.shape[1] == 2
    assert clip.pcm.shape[0] > 0
    # Stille am Rand (lead_in/tail) ist garantiert
    assert np.allclose(clip.pcm[0], 0.0)
    assert np.allclose(clip.pcm[-1], 0.0)
    assert calls["binary"] == 1 and calls["module"] == 0


def test_module_backend_when_available(monkeypatch, voice_file):
    t, calls = _make(monkeypatch, voice_file, module=lambda text: _mono())
    assert t.synth("Hallo") is not None
    assert calls["module"] == 1 and calls["binary"] == 0


def test_module_failure_falls_back_to_binary(monkeypatch, voice_file):
    def boom(text):
        raise RuntimeError("stimme kaputt")
    t, calls = _make(monkeypatch, voice_file, module=boom, binary=lambda text: _mono())
    assert t.synth("Hallo") is not None
    assert calls["module"] == 1 and calls["binary"] == 1


def test_all_backends_fail_returns_none(monkeypatch, voice_file):
    def boom(text):
        raise RuntimeError("piff")
    t, _ = _make(monkeypatch, voice_file, module=boom, binary=boom)
    assert t.synth("Hallo") is None   # nie Exception


def test_cache_avoids_second_synthesis(monkeypatch, voice_file):
    t, calls = _make(monkeypatch, voice_file, binary=lambda text: _mono())
    a = t.synth("Immer gleicher Satz")
    b = t.synth("Immer gleicher Satz")
    assert calls["binary"] == 1
    assert np.array_equal(a.pcm, b.pcm)
    assert a is not b
    t.clear_cache()
    t.synth("Immer gleicher Satz")
    assert calls["binary"] == 2


def test_synth_async_via_thread(monkeypatch, voice_file):
    import asyncio
    t, _ = _make(monkeypatch, voice_file, binary=lambda text: _mono())
    clip = asyncio.run(t.synth_async("Hallo"))
    assert clip is not None and clip.pcm.shape[1] == 2


def test_unvollstaendige_sprachdaten(monkeypatch, tmp_path):
    import importlib.util
    from types import SimpleNamespace
    from djqwen.dj.tts import _has_piper_module

    pkg = SimpleNamespace(origin=str(tmp_path / "__init__.py"))
    monkeypatch.setattr(importlib.util, "find_spec", lambda name: pkg)
    assert not _has_piper_module()
    data = tmp_path / "espeak-ng-data"
    data.mkdir()
    for name in ("phondata", "phontab", "phonindex", "intonations"):
        (data / name).touch()
    assert _has_piper_module()
