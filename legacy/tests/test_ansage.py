"""Ansage: Text-Vorbereitung + Backend-Kette (Binary -> piper-tts -> stumm).

Ohne echtes Piper: subprocess.run wird monkeygepatcht. Der echte-Piper-Test wird
uebersprungen, wenn das Piper-Binary oder die Stimme auf diesem Rechner fehlt.

Format-Hinweis (in player.py geprueft): player._mix_voice erwartet int16-Blocks
(1, n*2) bei 48 kHz Stereo und resampelt selbst nicht – fuer die Konvertierung
zustaendig ist ansage.to_stereo48k(). Piper selbst liefert die native Samplerate
der Stimme (z.B. 22050 Hz mono); die wird hier bewusst NICT hart geprueft.
"""
import os
import subprocess
import sys
import wave

import numpy as np
import pytest

pytest.importorskip("av")  # to_stereo48k benoetigt PyAV (Pflichtabhaengigkeit des Players)

from djqwen import ansage  # noqa: E402
from djqwen.ansage import LEAD_IN, TAIL, Ansager, spoken_title, text_for  # noqa: E402

PIPER_BIN = os.path.expanduser("~/.local/bin/piper")
VOICE = os.path.expanduser("~/.local/share/piper-voices/de_DE-thorsten-medium.onnx")


# ------------------------------------------------------------- Text-Vorbereitung
def test_spoken_title_strips_noise_and_splits():
    title, artist = spoken_title("Rammstein - Du Hast (Official Video)", "Rammstein - Topic")
    assert title == "Du Hast"
    assert artist == "Rammstein"


def test_spoken_title_keeps_unrelated_brackets():
    title, artist = spoken_title("A Night at the Opera [Remaster]")
    assert title == "A Night at the Opera"  # "remaster" gilt als Video-Muell
    assert artist == ""


def test_spoken_title_fallback_name():
    title, artist = spoken_title("  ", "")
    assert title == "der nächste Titel"
    assert artist == ""


def test_text_for():
    assert text_for("Du Hast", "Rammstein") == "Jetzt kommt: Du Hast von Rammstein!"
    assert text_for("Du Hast") == "Jetzt kommt: Du Hast!"


# ------------------------------------------------------------------ Mock-Backends
@pytest.fixture
def voice_file(tmp_path):
    """Existierende (wenn auch leere) .onnx: Ansager gilt als 'available'."""
    p = tmp_path / "de_DE-test-medium.onnx"
    p.write_bytes(b"")
    return str(p)


def _write_wav(path: str, rate: int = 22050, seconds: float = 0.5) -> None:
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(np.zeros(int(rate * seconds), dtype=np.int16).tobytes())


class _FakeChunk:
    audio_int16_array = np.zeros(11025, dtype=np.int16)  # 0,5 s @ 22050
    sample_rate = 22050


class _FakeVoice:
    def synthesize(self, text: str):
        return [_FakeChunk()]


def _ok_run(wav_seconds: float = 0.5):
    """subprocess.run-Ersatz: schreibt eine Stumm-WAV auf den -f-Pfad."""
    calls = []

    def run(cmd, **kwargs):
        calls.append((cmd, kwargs))
        _write_wav(cmd[cmd.index("-f") + 1], seconds=wav_seconds)
        return subprocess.CompletedProcess(cmd, 0, stdout=b"", stderr=b"")

    return run, calls


def test_missing_voice_is_silent(tmp_path):
    a = Ansager(str(tmp_path / "fehlt.onnx"))
    assert not a.available
    assert a.synth("Hallo") is None


def test_binary_backend(voice_file, monkeypatch):
    run, calls = _ok_run(wav_seconds=0.5)
    monkeypatch.setattr(ansage.subprocess, "run", run)
    a = Ansager(voice_file, {"DjQwen": "DJ Kwen"}, piper_bin=sys.executable)
    out = a.synth("Hallo DjQwen")

    # Aufruf wie der `tts`-Wrapper: -m <dateiname ohne .onnx>, --data-dir = Stimme-Ordner
    cmd, kwargs = calls[0]
    assert cmd[cmd.index("-m") + 1] == "de_DE-test-medium"
    assert cmd[cmd.index("--data-dir") + 1] == os.path.dirname(voice_file)
    assert kwargs["input"] == b"Hallo DJ Kwen"  # say_as wird vorher ersetzt

    # Player-Blockformat: (1, n*2) int16, 48 kHz, Stille davor/danach
    assert out is not None and out.dtype == np.int16 and out.shape[0] == 1
    seconds = out.shape[1] / 2 / ansage.SAMPLE_RATE
    assert abs(seconds - (LEAD_IN + 0.5 + TAIL)) < 0.05
    assert a.available and a._bin is not None


def test_binary_missing_falls_back_to_module(voice_file, monkeypatch):
    def no_run(*a, **kw):  # darf gar nicht erst aufgerufen werden
        raise AssertionError("subprocess.run bei fehlendem Binary")

    monkeypatch.setattr(ansage.subprocess, "run", no_run)
    monkeypatch.setattr(Ansager, "_load", lambda self: _FakeVoice())
    a = Ansager(voice_file, piper_bin="/gibt/es/nicht/piper")
    assert a._bin is None
    out = a.synth("Hallo")
    assert out is not None and a.available


def test_binary_error_falls_back_to_module(voice_file, monkeypatch):
    def failing(cmd, **kwargs):
        return subprocess.CompletedProcess(cmd, 1, stdout=b"", stderr=b"phonemefeehler")

    monkeypatch.setattr(ansage.subprocess, "run", failing)
    monkeypatch.setattr(Ansager, "_load", lambda self: _FakeVoice())
    a = Ansager(voice_file, piper_bin=sys.executable)
    out = a.synth("Hallo")
    assert out is not None and a.available  # Binary bleibt fuer spaeter erhalten


def test_broken_binary_gives_up_on_it_once(voice_file, monkeypatch):
    def boom(cmd, **kwargs):
        raise OSError("Binary kaputt")

    monkeypatch.setattr(ansage.subprocess, "run", boom)
    monkeypatch.setattr(Ansager, "_load", lambda self: _FakeVoice())
    a = Ansager(voice_file, piper_bin=sys.executable)
    assert a.synth("Hallo") is not None
    assert a._bin is None  # zweiter Aufruf wuerde das kaputte Binary nicht erneut starten


def test_no_backend_at_all_is_silent(voice_file, monkeypatch):
    def boom(cmd, **kwargs):
        raise OSError("kein Piper installiert")

    monkeypatch.setattr(ansage.subprocess, "run", boom)
    monkeypatch.setitem(sys.modules, "piper", None)  # `import piper` -> ImportError
    a = Ansager(voice_file, piper_bin=sys.executable)
    assert a.synth("Hallo") is None   # nicht gesprochen, aber kein Absturz
    assert not a.available


def test_constructor_two_args_still_works():
    # Oeffentliche Signatur, wie player.py sie gebaut hat (genau 2 Argumente):
    a = Ansager("irgendwas.onnx", {"A": "B"})
    assert isinstance(a.say_as, dict) and a.say_as == {"A": "B"}


# ------------------------------------------------------------------- echtes Piper
@pytest.mark.skipif(not os.path.exists(PIPER_BIN), reason=f"Piper-Binary fehlt: {PIPER_BIN}")
@pytest.mark.skipif(not os.path.exists(VOICE), reason=f"Piper-Stimme fehlt: {VOICE}")
def test_real_piper_binary(tmp_path):
    # 1) Rohe WAV wie der `tts`-Wrapper: Datei > 44 Byte (WAV-Header) und dekodierbar.
    raw = tmp_path / "hallo.wav"
    subprocess.run(
        [PIPER_BIN, "-m", os.path.basename(VOICE).removesuffix(".onnx"),
         "--data-dir", os.path.dirname(VOICE), "-f", str(raw)],
        input=b"Hallo", timeout=60, check=True)
    assert raw.stat().st_size > 44
    with wave.open(str(raw), "rb") as w:
        assert w.getnframes() > 0
        w.readframes(w.getnframes())
        # Native Samplerate der Stimme, bewusst nicht auf 48 kHz/Stereo geprueft:
        # ansage.to_stereo48k resampelt, player._mix_voice erwartet 48-kHz-Stereo-Blocks.

    # 2) Ueber den Ansager: Blockformat (1, n*2) int16, deutlich laenger als die Pausen.
    a = Ansager(VOICE, piper_bin=PIPER_BIN)
    block = a.synth("Hallo")
    assert block is not None and block.shape[0] == 1 and block.dtype == np.int16
    assert block.shape[1] / 2 / ansage.SAMPLE_RATE > LEAD_IN + TAIL
    assert a.available
