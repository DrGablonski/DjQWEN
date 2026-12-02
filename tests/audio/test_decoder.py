import numpy as np
import pytest

from djqwen.audio.decoder import (Decoder, estimate_lufs, first_loud_frame, last_loud_frame,
                                  sample_lufs)
from djqwen.audio.testing import tone_pcm
from djqwen.model import SAMPLE_RATE, MediaError


def _read_all(dec):
    parts = []
    while (arr := dec.read()) is not None:
        parts.append(arr)
    return np.concatenate(parts)


@pytest.mark.parametrize("codec,ext", [("pcm_f32le", "wav"), ("aac", "m4a")])
def test_decode_full_file(tones, codec, ext):
    path = tones("a", [(2.0, 440, 0.5)], codec=codec, ext=ext)
    dec = Decoder(str(path))
    pcm = _read_all(dec)
    dec.close()
    assert pcm.dtype == np.float32 and pcm.shape[1] == 2
    assert abs(len(pcm) / SAMPLE_RATE - 2.0) < 0.05
    assert abs(dec.duration - 2.0) < 0.05
    assert 0.45 < np.abs(pcm).max() < 0.55


def test_seek_is_sample_exact(tones):
    # 1 s 440 Hz, dann 1 s Stille, dann 1 s 880 Hz
    path = tones("s", [(1.0, 440, 0.5), (1.0, 0, 0), (1.0, 880, 0.5)])
    dec = Decoder(str(path))
    dec.seek(2.0)
    first = dec.read()
    assert dec.pos_frames - len(first) == 2 * SAMPLE_RATE
    ref = tone_pcm([(1.0, 440, 0.5), (1.0, 0, 0), (1.0, 880, 0.5)])
    assert np.allclose(first[:100], ref[2 * SAMPLE_RATE:2 * SAMPLE_RATE + 100], atol=1e-4)
    dec.seek(0.5)
    blk = dec.read()
    assert dec.pos_frames - len(blk) == SAMPLE_RATE // 2
    dec.close()


def test_open_errors(tmp_path):
    with pytest.raises(MediaError):
        Decoder(str(tmp_path / "fehlt.wav"))
    junk = tmp_path / "kaputt.mp3"
    junk.write_bytes(b"\x00garbage" * 100)
    with pytest.raises(MediaError):
        Decoder(str(junk))


def test_silence_helpers():
    pcm = tone_pcm([(0.5, 0, 0), (1.0, 440, 0.5), (0.25, 0, 0)])
    thr = 10 ** (-50 / 20)
    first = first_loud_frame(pcm, thr)
    last = last_loud_frame(pcm, thr)
    assert abs(first - 0.5 * SAMPLE_RATE) < 200
    assert abs(last - 1.5 * SAMPLE_RATE) < 50
    assert first_loud_frame(np.zeros((1000, 2), np.float32), thr) is None


def test_lufs_estimate_matches_theory(tones):
    # Sinus 0.25 auf beiden Kanaelen: -15.05 dBFS RMS je Kanal -> -12.04 + (-0.691) ~ -12.7 LUFS
    pcm = tone_pcm([(4.0, 440, 0.25)])
    assert estimate_lufs(pcm) == pytest.approx(-12.73, abs=0.3)
    # 6 dB leiser -> 6 LU leiser
    assert estimate_lufs(pcm * 0.5) == pytest.approx(-18.75, abs=0.3)
    assert estimate_lufs(np.zeros((48000 * 2, 2), np.float32)) is None
    path = tones("l", [(30.0, 440, 0.25)])
    assert sample_lufs(str(path), 30.0) == pytest.approx(-12.73, abs=0.4)
