import threading
import time

import numpy as np
import pytest

from djqwen.audio.engine import EngineSettings, Ramp, RingBuffer, _soft_clip
from djqwen.audio.output import NullOutput, SoundDeviceOutput
from djqwen.audio.testing import make_playable, tone_pcm
from djqwen.model import SAMPLE_RATE, MediaError, PlayState, VoiceClip

SR = SAMPLE_RATE
# natuerliche maximale Sample-Differenz eines 880-Hz-Sinus mit Amplitude 0.5 ~ 0.058
MAX_STEP = 0.08


def rms_windows(pcm, win=0.05):
    n = int(win * SR)
    k = len(pcm) // n
    x = pcm[: k * n, 0].reshape(k, n)
    return np.sqrt((x.astype(np.float64) ** 2).mean(axis=1))


def trim_silence(pcm, thr=1e-3):
    nz = np.flatnonzero(np.abs(pcm[:, 0]) > thr)
    return pcm[nz[0]: nz[-1] + 1] if nz.size else pcm[:0]


def settings(**kw):
    base = dict(crossfade=1.0, prepare_seconds=1.0, normalize=False)
    base.update(kw)
    return EngineSettings(**base)


# --------------------------------------------------------------------------- Bausteine
def test_ring_buffer_wraps_and_underruns():
    ring = RingBuffer(10)
    a = np.arange(16, dtype=np.float32).reshape(8, 2)
    ring.write(a)
    out = np.empty((6, 2), np.float32)
    assert ring.read_into(out) == 6
    ring.write(a[:6])                        # schreibt ueber das Ende hinaus
    out2 = np.empty((10, 2), np.float32)
    assert ring.read_into(out2) == 8
    assert np.array_equal(out2[:2], a[6:8]) and np.array_equal(out2[2:8], a[:6])
    assert np.all(out2[8:] == 0) and ring.underruns == 1


def test_ramp_equal_power():
    out, inn = Ramp(1.0), Ramp(0.0)
    out.go(0.0, 1000, "eq")
    inn.go(1.0, 1000, "eq")
    a, b = out.take(1000), inn.take(1000)
    assert np.allclose(a ** 2 + b ** 2, 1.0, atol=1e-5)
    assert out.at_zero() and inn.value == 1.0


def test_soft_clip_bounds():
    x = np.linspace(-5, 5, 1001, dtype=np.float32)[:, None].repeat(2, axis=1)
    y = _soft_clip(x)
    assert np.abs(y).max() <= 1.0 and np.all(np.diff(y[:, 0]) >= 0)
    small = np.full((10, 2), 0.5, np.float32)
    assert np.array_equal(_soft_clip(small), small)


# --------------------------------------------------------------------------- Wiedergabe
def test_crossfade_silence_aware_and_equal_power(rig, tones):
    a = tones("a", [(0.5, 0, 0), (3.0, 440, 0.5), (1.5, 0, 0)])   # Anfangs- + Endstille
    b = tones("b", [(0.7, 0, 0), (3.0, 660, 0.5)])
    # Getaktet wie echte Wiedergabe (nur schneller): mit speed=None holt der Mixer den Decoder
    # ein, bevor dieser das Dateiende kennt – die Endstille ist dann noch unbekannt und der
    # Crossfade startet nach Nenndauer (zufaellig 0.3–1.5 s zu lang). Real puffert der Decoder
    # >= 16 s voraus, das Ende ist also lange vor dem Crossfade bekannt.
    r = rig(settings=settings(), speed=8.0)
    r.engine.load(make_playable(a))
    r.engine.queue_next(make_playable(b))
    r.wait_stopped()
    pcm = trim_silence(r.out.recorded())
    # Stille vorne/hinten getrimmt, 1 s Ueberlappung: 3 + 3 - 1 = 5 s
    assert abs(len(pcm) / SR - 5.0) < 0.06
    rms = rms_windows(pcm)
    steady = 0.5 / np.sqrt(2)
    # nirgends ein Loch oder ein Buckel: Equal-Power haelt den Pegel (unkorrelierte Toene)
    assert rms.min() > steady * 0.85 and rms.max() < steady * 1.15
    types = r.types()
    assert types.index("engine.track_ending") < types.index("engine.track_finished")
    started = r.of("engine.track_started")
    assert [e.data["crossfade"] for e in started] == [0.0, 1.0]
    reasons = [e.data["reason"] for e in r.of("engine.track_finished")]
    assert reasons == ["crossfade", "eof"]


def test_queue_next_crossfade_overrides_setting(rig, tones):
    a = tones("a", [(3.0, 440, 0.5)])
    b = tones("b", [(3.0, 660, 0.5)])
    r = rig(settings=settings(crossfade=1.0, trim_lead=False, tail_detect=False), speed=8.0)
    r.engine.load(make_playable(a))
    r.engine.queue_next(make_playable(b), crossfade=0.5)
    r.wait_stopped()
    assert [e.data["crossfade"] for e in r.of("engine.track_started")] == [0.0, 0.5]


def test_crossfade_shape_old_down_new_up(rig, tones):
    a = tones("a", [(3.0, 440, 0.5)])
    b = tones("b", [(3.0, 3000, 0.5)])
    r = rig(settings=settings(crossfade=2.0, trim_lead=False, tail_detect=False))
    r.engine.load(make_playable(a))
    r.engine.queue_next(make_playable(b))
    r.wait_stopped()
    pcm = trim_silence(r.out.recorded())[:, 0]
    xf = pcm[int(1.0 * SR): int(3.0 * SR)]
    # Anteile per Projektion auf die beiden Frequenzen messen (je 100 ms)
    n = int(0.1 * SR)
    t = np.arange(n) / SR
    old_lv, new_lv = [], []
    for i in range(0, len(xf) - n + 1, n):
        seg = xf[i:i + n].astype(np.float64)
        def amp(f, seg=seg):
            return 2 * np.hypot((seg * np.sin(2 * np.pi * f * t)).mean(),
                                (seg * np.cos(2 * np.pi * f * t)).mean())
        old_lv.append(amp(440))
        new_lv.append(amp(3000))
    old_lv, new_lv = np.array(old_lv), np.array(new_lv)
    assert np.all(np.diff(old_lv) < 0.01) and np.all(np.diff(new_lv) > -0.01)
    assert old_lv[0] > 0.45 and new_lv[0] < 0.1 and old_lv[-1] < 0.1 and new_lv[-1] > 0.45
    power = (old_lv / 0.5) ** 2 + (new_lv / 0.5) ** 2
    assert np.allclose(power, 1.0, atol=0.08)


def test_no_clipping_at_300_percent(rig, tones):
    a = tones("loud", [(1.5, 440, 0.95)])
    r = rig(settings=settings(volume=300))
    r.engine.load(make_playable(a))
    r.wait_stopped()
    pcm = r.out.recorded()
    assert np.abs(pcm).max() <= 1.0
    assert np.abs(pcm).max() > 0.9          # Limiter regelt, macht aber nicht leise
    assert np.abs(np.diff(pcm[:, 0])).max() < 0.5


def test_loudness_normalization(rig, tones):
    quiet = tones("q", [(4.0, 440, 0.1)])
    loud = tones("l", [(4.0, 440, 0.8)])
    r = rig(settings=settings(normalize=True, crossfade=0.0, target_lufs=-14.0))
    r.engine.load(make_playable(quiet))
    r.engine.queue_next(make_playable(loud))
    r.wait_stopped()
    rms = rms_windows(trim_silence(r.out.recorded()), 0.5)
    first, second = rms[1:6].mean(), rms[-6:-1].mean()
    assert abs(20 * np.log10(first / second)) < 1.0
    # -14 LUFS fuer Sinus auf 2 Kanaelen: RMS je Kanal ~ -16.3 dBFS
    assert abs(20 * np.log10(second) - (-14 + 0.691 - 3.01)) < 1.0


def test_stream_loudness_estimate(rig, tones):
    loud = tones("ls", [(8.0, 440, 0.8)])
    r = rig(settings=settings(normalize=True, stream_lufs_seconds=2.0))
    p = make_playable(loud)
    p.is_local = False                      # wie ein Stream: Engine schaetzt selbst beim Dekodieren
    r.engine.load(p)
    r.wait_stopped()
    rms = rms_windows(trim_silence(r.out.recorded()), 0.5)
    assert abs(20 * np.log10(rms[-4]) - (-14 + 0.691 - 3.01)) < 1.0


def test_track_loudness_tag_wins(rig, tones):
    a = tones("t", [(2.0, 440, 0.5)])
    r = rig(settings=settings(normalize=True))
    p = make_playable(a)
    p.track.loudness_lufs = -8.0            # angeblich 6 dB lauter als Ziel -> -6 dB
    r.engine.load(p)
    r.wait_stopped()
    rms = rms_windows(trim_silence(r.out.recorded()), 0.5)
    assert abs(20 * np.log10(rms[1] / (0.5 / np.sqrt(2))) + 6.0) < 0.5


def test_pause_resume_without_jumps(rig, tones):
    a = tones("p", [(3.0, 440, 0.5)])
    r = rig(settings=settings(), speed=8.0)
    r.engine.load(make_playable(a))
    r.wait(lambda: r.engine.position > 1.0)
    r.engine.pause(0.1)
    assert r.engine.state == PlayState.PAUSED
    time.sleep(0.1)
    p1 = r.engine.position
    time.sleep(0.15)
    assert r.engine.position == pytest.approx(p1, abs=1e-6)     # Position steht
    r.engine.resume(0.1)
    assert r.engine.state == PlayState.PLAYING
    r.wait_stopped()
    pcm = r.out.recorded()
    assert np.abs(np.diff(pcm[:, 0])).max() < MAX_STEP        # kein Knacken
    # nichts verloren/doppelt: Tonlaenge (ohne Pausen-Stille) = 3 s
    loud = np.abs(pcm[:, 0]) > 1e-4
    assert abs(loud.sum() / SR - 3.0) < 0.1
    # 440-Hz-Phase laeuft lueckenlos weiter: Nulldurchgaenge passen zur Dauer
    sig = pcm[loud, 0]
    crossings = np.count_nonzero(np.diff(np.signbit(sig)))
    assert abs(crossings - 2 * 440 * 3.0) < 10


def test_seek_jumps_exactly_and_softly(rig, tones):
    a = tones("k", [(2.0, 440, 0.5), (2.0, 880, 0.5)])
    r = rig(settings=settings(), speed=8.0)
    r.engine.load(make_playable(a))
    r.wait(lambda: r.engine.position > 0.5)
    r.engine.seek(3.0)
    r.wait(lambda: r.engine.position >= 3.0)
    assert r.engine.position < 3.3
    r.wait_stopped()
    pcm = r.out.recorded()
    assert np.abs(np.diff(pcm[:, 0])).max() < MAX_STEP
    loud = np.abs(pcm[:, 0]) > 1e-4
    total = loud.sum() / SR
    assert 1.4 < total < 2.4                 # ~0.5-0.8 s vom Anfang + 1 s ab 3.0


def test_stop_fades_and_reports(rig, tones):
    a = tones("st", [(5.0, 440, 0.5)])
    r = rig(settings=settings(), speed=8.0)
    r.engine.load(make_playable(a))
    r.wait(lambda: r.engine.position > 0.5)
    r.engine.stop(0.2)
    assert r.engine.state == PlayState.STOPPED
    r.wait(lambda: r.of("engine.track_finished"))
    assert r.of("engine.track_finished")[0].data["reason"] == "stopped"
    time.sleep(0.05)
    pcm = r.out.recorded()
    assert np.abs(np.diff(pcm[:, 0])).max() < MAX_STEP
    assert r.engine.position == 0.0


def test_load_replaces_with_short_fade(rig, tones):
    a = tones("r1", [(5.0, 440, 0.5)])
    b = tones("r2", [(1.0, 660, 0.5)])
    r = rig(settings=settings(), speed=8.0)
    r.engine.load(make_playable(a))
    r.wait(lambda: r.engine.position > 0.5)
    r.engine.load(make_playable(b), fade_in=0.05)
    r.wait_stopped()
    reasons = [e.data["reason"] for e in r.of("engine.track_finished")]
    assert reasons == ["replaced", "eof"]
    assert np.abs(np.diff(r.out.recorded()[:, 0])).max() < MAX_STEP


def test_crossfade_now(rig, tones):
    a = tones("c1", [(10.0, 440, 0.5)])
    b = tones("c2", [(1.0, 660, 0.5)])
    r = rig(settings=settings(crossfade=6.0), speed=8.0)
    r.engine.load(make_playable(a))
    assert r.engine.crossfade_now() is False
    r.engine.queue_next(make_playable(b))
    r.wait(lambda: r.engine.position > 0.3)
    assert r.engine.crossfade_now(0.3) is True
    r.wait_stopped()
    started = r.of("engine.track_started")
    assert len(started) == 2 and started[1].data["crossfade"] == pytest.approx(0.3, abs=0.01)


def test_voice_ducks_music_smoothly(rig, tones):
    a = tones("d", [(4.0, 440, 0.5)])
    taps = []
    r = rig(settings=settings(duck_attack=0.2, duck_release=0.3), speed=None,
            tap=lambda pcm, pos: taps.append((float(np.abs(pcm).max()), pos)))
    voice = tone_pcm([(1.0, 2000, 0.3)])
    r.engine.load(make_playable(a))
    r.wait(lambda: r.engine.position > 0.5)
    r.engine.say(VoiceClip(pcm=voice, text="Hallo", kind="shout"), duck_db=-12)
    r.wait_stopped()
    assert [e.type for e in r.of("engine.voice_started")] == ["engine.voice_started"]
    assert r.of("engine.voice_finished")[0].data["text"] == "Hallo"
    pcm = trim_silence(r.out.recorded())[:, 0]
    # Musik-Anteil (440 Hz) in 50-ms-Fenstern messen
    n = int(0.05 * SR)
    t = np.arange(n) / SR
    lv = []
    for i in range(0, len(pcm) - n + 1, n):
        seg = pcm[i:i + n].astype(np.float64)
        lv.append(2 * np.hypot((seg * np.sin(2 * np.pi * 440 * t)).mean(),
                               (seg * np.cos(2 * np.pi * 440 * t)).mean()))
    lv = np.array(lv)
    assert lv.max() > 0.45
    assert lv.min() == pytest.approx(0.5 * 10 ** (-12 / 20), abs=0.03)
    assert np.abs(np.diff(lv)).max() < 0.15         # Rampen, keine Spruenge
    # PcmTap sieht die Musik OHNE Stimme und ohne Ducking, Positionen steigen
    assert max(p for p, _ in taps) <= 0.51
    pos = [p for _, p in taps]
    assert all(b >= a for a, b in zip(pos, pos[1:], strict=False))


def test_voice_while_stopped(rig):
    r = rig(settings=settings(), speed=None)
    r.engine.say(VoiceClip(pcm=tone_pcm([(0.5, 1000, 0.3)])[:, 0], text="Mono"))
    r.wait(lambda: r.of("engine.voice_finished"))
    time.sleep(0.05)
    pcm = trim_silence(r.out.recorded())
    assert abs(len(pcm) / SR - 0.5) < 0.05


def test_load_errors_raise_media_error(rig, tmp_path):
    r = rig(settings=settings())
    with pytest.raises(MediaError):
        r.engine.load(make_playable(tmp_path / "gibtsnicht.wav"))
    assert r.engine.state == PlayState.STOPPED


def test_decoder_error_mid_track_is_reported(rig, tones, monkeypatch):
    from djqwen.audio import decoder as decmod
    a = tones("e", [(3.0, 440, 0.5)])
    r = rig(settings=settings())
    orig = decmod.Decoder.read
    calls = {"n": 0}

    def flaky(self):
        calls["n"] += 1
        if calls["n"] > 20:
            raise MediaError("Netz weg")
        return orig(self)

    monkeypatch.setattr(decmod.Decoder, "read", flaky)
    r.engine.load(make_playable(a))
    r.wait(lambda: r.of("engine.track_finished"))
    assert r.of("engine.error")[0].data["message"] == "Netz weg"
    assert r.of("engine.track_finished")[0].data["reason"] == "error"
    r.wait(lambda: r.engine.state == PlayState.STOPPED)


def test_gapless_without_crossfade(rig, tones):
    a = tones("g1", [(1.0, 440, 0.5), (0.5, 0, 0)])
    b = tones("g2", [(0.3, 0, 0), (1.0, 440, 0.5)])
    # getaktet statt speed=None: Endstille muss bekannt sein, bevor der Mixer dort ankommt
    # (siehe test_crossfade_silence_aware_and_equal_power)
    r = rig(settings=settings(crossfade=0.0), speed=8.0)
    r.engine.load(make_playable(a))
    r.engine.queue_next(make_playable(b))
    r.wait_stopped()
    pcm = trim_silence(r.out.recorded())
    assert abs(len(pcm) / SR - 2.0) < 0.03          # Stille dazwischen entfernt


def test_missing_audio_device_never_crashes(tones):
    from djqwen.audio.engine import Engine
    out = SoundDeviceOutput(device="gibt-es-nicht-4711")
    errors = []
    eng = Engine(settings(), out, lambda ev: errors.append(ev))
    eng.start()
    try:
        assert eng.audio_ok is False
        assert any(e.type == "engine.error" and e.data["where"] == "audio" for e in errors)
        eng.load(make_playable(tones("x", [(2.0, 440, 0.5)])))
        time.sleep(0.4)
        assert 0.1 < eng.position < 1.0        # laeuft im Fallback in Echtzeit weiter
    finally:
        eng.close()


def test_close_leaves_no_threads(rig, tones):
    before = {t.name for t in threading.enumerate()}
    r = rig(settings=settings(), speed=1.0)
    r.engine.load(make_playable(tones("z1", [(30.0, 440, 0.5)])))
    r.engine.queue_next(make_playable(tones("z2", [(30.0, 440, 0.5)])))
    time.sleep(0.1)
    r.close()
    time.sleep(0.05)
    left = [t.name for t in threading.enumerate()
            if t.name.startswith("djqwen") and t.name not in before]
    assert left == []


def test_position_and_duration(rig, tones):
    r = rig(settings=settings(), speed=4.0)
    r.engine.load(make_playable(tones("pd", [(3.0, 440, 0.5)])))
    assert r.engine.duration == pytest.approx(3.0, abs=0.05)
    r.wait(lambda: r.engine.position > 1.0)
    p1 = r.engine.position
    time.sleep(0.25)                           # 1 s Songzeit bei 4x
    assert r.engine.position - p1 == pytest.approx(1.0, abs=0.25)


def test_start_at(rig, tones):
    r = rig(settings=settings(), speed=None)
    r.engine.load(make_playable(tones("sa", [(1.0, 440, 0.5), (1.0, 880, 0.5)])), start_at=1.0)
    assert r.engine.position >= 1.0
    r.wait_stopped()
    loud = np.abs(r.out.recorded()[:, 0]) > 1e-4
    assert abs(loud.sum() / SR - 1.0) < 0.05


def test_null_output_realtime_pace():
    out = NullOutput(speed=1.0)
    out.start(lambda buf: 0)
    time.sleep(0.3)
    out.stop()
    assert 0.2 * SR < out.pulled_frames < 0.45 * SR


def test_make_deck_concurrent_registration_loses_no_deck(rig, tones):
    """_decks_all wird aus mehreren Threads ergaenzt – kein Deck darf verloren gehen."""
    a = tones("a", [(2.0, 440, 0.5)])
    b = tones("b", [(2.0, 660, 0.5)])
    r = rig(settings=settings())
    eng = r.engine
    b_done = threading.Event()
    a_thread = {}

    class SlowThread:
        def is_alive(self):
            if threading.get_ident() == a_thread.get("id"):
                b_done.wait(0.5)       # Thread A wird mitten in der Neuzuweisung unterbrochen
            return True

        ident = 1

        def join(self, timeout=None):
            pass

    class Dummy:
        thread = SlowThread()

        def close(self):
            pass
    eng._decks_all.append(Dummy())
    made = {}

    def run_a():
        a_thread["id"] = threading.get_ident()
        made["a"] = eng._make_deck(make_playable(a), 0.0, True)

    def run_b():
        made["b"] = eng._make_deck(make_playable(b), 0.0, True)
        b_done.set()
    ta = threading.Thread(target=run_a)
    ta.start()
    time.sleep(0.05)
    tb = threading.Thread(target=run_b)
    tb.start()
    ta.join(5)
    tb.join(5)
    assert made["a"] in eng._decks_all and made["b"] in eng._decks_all
    for d in (made["a"], made["b"]):
        d.close()


def test_cancel_voice_stops_announcement_and_releases_duck(rig, tones):
    a = tones("a", [(20.0, 440, 0.5)])
    r = rig(settings=settings(), speed=2.0)
    r.engine.load(make_playable(a))
    r.engine.say(VoiceClip(pcm=tone_pcm([(30.0, 1500, 0.2)]), text="lang"))
    r.engine.say(VoiceClip(pcm=tone_pcm([(30.0, 1500, 0.2)]), text="danach"))
    r.wait(lambda: r.of("engine.voice_started"))
    r.engine.cancel_voice(0.05)
    r.wait(lambda: r.of("engine.voice_finished"), timeout=1.0)
    time.sleep(0.3)
    assert [e.data["text"] for e in r.of("engine.voice_started")] == ["lang"]
    assert [e.data["text"] for e in r.of("engine.voice_finished")] == ["lang"]
    r.wait(lambda: r.engine._duck.value > 0.99, timeout=2.0)
    r.engine.cancel_voice()          # ohne Ansage: harmlos


def test_seek_watchdog_ends_hanging_deck(rig, tones):
    """Fund 11: haengt das Neuoeffnen/Spulen (toter Server), bleibt das Deck nicht ewig stumm
    im Zustand "seeking" – nach ``seek_timeout`` endet es mit Fehler."""
    a = tones("a", [(6.0, 440, 0.5)])
    r = rig(settings=settings(seek_timeout=0.3), speed=2.0)
    r.engine.load(make_playable(a))
    deck = r.engine._main
    release = threading.Event()
    deck._dec.seek = lambda s: release.wait(5)
    r.engine.seek(2.0)
    try:
        r.wait(lambda: any(e.data.get("reason") == "error"
                           for e in r.of("engine.track_finished")), timeout=3.0)
        assert any(e.data.get("where") == "decoder" for e in r.of("engine.error"))
        assert r.engine._seeking is None and r.engine._main is None
    finally:
        release.set()


def test_seek_watchdog_switches_to_queued_successor(rig, tones):
    a = tones("a", [(6.0, 440, 0.5)])
    b = tones("b", [(2.0, 660, 0.5)])
    r = rig(settings=settings(seek_timeout=0.3), speed=2.0)
    r.engine.load(make_playable(a))
    r.engine.queue_next(make_playable(b))
    release = threading.Event()
    r.engine._main._dec.seek = lambda s: release.wait(5)
    r.engine.seek(2.0)
    try:
        r.wait(lambda: len(r.of("engine.track_started")) == 2, timeout=3.0)
        fin = r.of("engine.track_finished")
        r.wait(lambda: any(e.data.get("reason") == "error" for e in r.of("engine.track_finished")),
               timeout=2.0)
        assert fin is not None
    finally:
        release.set()
