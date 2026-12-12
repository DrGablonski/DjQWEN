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


async def test_decoder_sends_headers_for_http(tmp_path):
    """Jellyfin-Streams authentifizieren per Header (PyAV-Option ``headers``) statt Query."""
    import asyncio

    from aiohttp import web
    from aiohttp.test_utils import TestServer

    from djqwen.audio.decoder import Decoder
    from djqwen.audio.testing import write_tone
    from djqwen.model import MediaError

    data = write_tone(tmp_path / "s.wav", [(1.0, 440, 0.4)]).read_bytes()
    seen = []

    async def handler(r):
        seen.append(r.headers.get("Authorization"))
        if r.headers.get("Authorization") != 'MediaBrowser Token="k1"':
            return web.Response(status=401)
        return web.Response(body=data, content_type="audio/wav")
    app = web.Application()
    app.router.add_get("/s", handler)
    srv = TestServer(app)
    await srv.start_server()
    try:
        url = str(srv.make_url("/s"))

        def run():
            dec = Decoder(url, headers={"Authorization": 'MediaBrowser Token="k1"'})
            n = 0
            while (arr := dec.read()) is not None:
                n += len(arr)
            dec.seek(0.5)                       # Neuoeffnen/Seek behaelt die Header
            m = 0
            while (arr := dec.read()) is not None:
                m += len(arr)
            dec.close()
            return n, m
        n, m = await asyncio.to_thread(run)
        assert n > 40000 and 20000 < m < n
        with pytest.raises(MediaError):
            await asyncio.to_thread(Decoder, url)
    finally:
        await srv.close()


def test_reopen_uses_same_options_and_timeout(monkeypatch, tmp_path):
    """Fund 11: _reopen oeffnet mit denselben Optionen/Timeouts wie der Konstruktor."""
    import av

    from djqwen.audio import decoder as decmod
    from djqwen.audio.testing import write_tone
    path = write_tone(tmp_path / "r.wav", [(1.0, 440, 0.4)])
    calls = []
    real = av.open

    def spy(loc, *a, **kw):
        calls.append(kw)
        return real(str(path), *a, **{k: v for k, v in kw.items() if k != "options"})
    monkeypatch.setattr(decmod.av, "open", spy)
    dec = decmod.Decoder("http://example.invalid/x", headers={"X-Emby-Token": "k"},
                         open_timeout=3.0, read_timeout=7.0)
    dec._reopen()
    dec.close()
    assert len(calls) == 2
    assert calls[1].get("timeout") == (3.0, 7.0)
    assert calls[1].get("options") == calls[0].get("options")
    assert "X-Emby-Token: k\r\n" in calls[1]["options"]["headers"]


def test_bad_packet_limit(tones):
    import av

    class BrokenPacket:
        def decode(self):
            raise av.error.InvalidDataError(1, "kaputtes Paket")

    dec = Decoder(str(tones("s", [(0.2, 440, 0.1)])))
    try:
        for _ in range(200):
            assert dec._safe_decode(BrokenPacket()) == []
        with pytest.raises(MediaError, match="defekte Audiopakete"):
            dec._safe_decode(BrokenPacket())
    finally:
        dec.close()
