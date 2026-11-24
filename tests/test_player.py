"""Player ohne WebRTC: laeuft lokal, LocalOutput haengt als einziger Sink am Hub.

Ohne echtes Audio-Geraet: LocalOutput wird gegen einen Fake-Stream getauscht
(`stream_factory`), der Player laeuft generell auch mit leerem Hub durch.
"""
import asyncio
import inspect
import tempfile
from types import SimpleNamespace

import numpy as np
import pytest

av = pytest.importorskip("av")

from djqwen.audio_out import LocalOutput  # noqa: E402
from djqwen.config import Config  # noqa: E402
from djqwen.hub import Hub  # noqa: E402
from djqwen import player as player_module  # noqa: E402
from djqwen.player import AUTOPLAY, Player  # noqa: E402
from djqwen.store import Track, TrackStore  # noqa: E402

SR = 48000


# --------------------------------------------------------------- Hilfsdinge
def _tone(path: str, freq: float = 300.0, seconds: float = 1.5) -> None:
    with av.open(path, mode="w") as box:
        stream = box.add_stream("aac", rate=SR)
        step = 1024
        for start in range(0, int(seconds * SR), step):
            t = (start + np.arange(step)) / SR
            val = (8000 * np.sin(2 * np.pi * freq * t)).astype(np.int16)
            arr = np.repeat(val, 2).reshape(1, -1)
            frame = av.AudioFrame.from_ndarray(arr, format="s16", layout="stereo")
            frame.sample_rate = SR
            frame.pts = start
            for pkt in stream.encode(frame):
                box.mux(pkt)
        for pkt in stream.encode():
            box.mux(pkt)


def _make_player(**overrides):
    """Player mit Basis-Config: ohne Video/Baer/Ansage, damit nichts gemausert wird."""
    d = tempfile.mkdtemp()
    cfg = Config(data_dir=d, enable_video=False, crossfade_seconds=0.0,
                 baer_enabled=False, ansage_enabled=False, **overrides)
    store = TrackStore(d + "/db", d + "/tmp")
    store.release_file = lambda key: None      # Testdateien nicht loeschen
    return Player(cfg, Hub(), store), d, store


def _store_with_track(store, key: str, path: str) -> None:
    store._tracks[key] = Track(key=key, url="", title=key)
    store.set_file(key, path)


class FakeStream:
    """Simuliert den sounddevice-OutputStream: der Test ruft den Callback selbst auf."""

    instances: list["FakeStream"] = []

    def __init__(self, **kwargs):
        self.kwargs = kwargs
        self.callback = kwargs["callback"]
        self.state = "created"
        self.latency = 0.01
        FakeStream.instances.append(self)

    def start(self):
        self.state = "running"

    def stop(self):
        self.state = "stopped"

    def close(self):
        self.state = "closed"


def _fill(stream: FakeStream, frames: int = 960, status=None) -> np.ndarray:
    """Ein Soundkarten-Fenster (frames, 2) int16 fuellen lassen; Rest bleibt 7 (unerreichbar)."""
    outdata = np.full((frames, 2), 7, dtype=np.int16)
    stream.callback(outdata, frames, None, status)
    return outdata


# ------------------------------------------------------------------- Player
def test_player_has_no_webrtc_left():
    src = inspect.getsource(player_module)
    assert "aiortc" not in src
    for gone in ("PeerAudioTrack", "PeerVideoTrack"):
        assert not hasattr(player_module, gone)
    for gone in ("add_peer_audio", "add_peer_video", "remove_peer"):
        assert not hasattr(Player, gone)


def test_pause_resume_toggle_and_volume():
    p, _, _ = _make_player()

    async def run():
        assert p.state == "stopped"
        assert p.pause() is False and p.resume() is False  # ohne Titel nichts zu tun
        p.state = "playing"
        assert p.pause() is True and p.state == "paused"
        assert p.toggle() == "playing" and p.state == "playing"  # toggle -> resume (braucht Loop)
        assert p.set_volume(500) == 300                    # Boost-Obergrenze
        assert p.set_volume(-10) == 0
        p.set_volume(120)

    asyncio.run(run())
    assert p.gain == pytest.approx(2.0)                    # 60 = Originalpegel


def test_enqueue_puts_human_requests_before_autoplay():
    p, _, _ = _make_player()
    p.enqueue("a", "ich")
    p.enqueue("z", AUTOPLAY)
    p.enqueue("b", "du")
    assert p.queue == [("a", "ich"), ("b", "du"), ("z", AUTOPLAY)]
    assert p.clear_queue() == 3 and p.queue == []


def test_status_counts_output_sinks():
    p, _, _ = _make_player()
    assert p.status()["peers"] == 0
    p.hub.new_sink()                # genau so haengt sich LocalOutput am Hub an
    assert p.status()["peers"] == 1


def test_baer_needs_a_sink_and_stays_quiet_without_one():
    p, _, _ = _make_player(baer_over_video=True)
    p.video_enabled = True
    p.baer = SimpleNamespace()
    p._source = SimpleNamespace(has_video=False)
    assert p._baer_active() is False           # ohne Abnehmer schlaeft der Baer (kein Endlos-Pfad)
    p.hub.new_sink()
    assert p._baer_active() is True            # mit LocalOutput-Sink (count == 1) laeuft er
    p.video_enabled = False
    assert p._baer_active() is False


def test_play_without_sink_finishes_without_audio_device():
    """Kein Geraet, kein Sink: Mix-Loop dekodiert, pushen verpufft, regulaires Ende."""
    p, d, store = _make_player()
    path = d + "/tone.m4a"
    _tone(path, 300.0, 1.5)
    _store_with_track(store, "t", path)
    events: list[str] = []

    async def on_event(name, data):
        events.append(name)

    p.on_event = on_event
    pushed: list[np.ndarray] = []
    p.hub.push_audio = pushed.append
    assert p.hub.count == 0

    async def run():
        await p.play(store.get("t"))
        for _ in range(200):
            await asyncio.sleep(0.05)
            if p.state == "stopped" and pushed:
                break
        await p.shutdown()

    asyncio.run(asyncio.wait_for(run(), 20))
    assert "queue-empty" in events                       # normales Ende, kein Haengen
    seconds = sum(b.shape[1] // 2 for b in pushed) / SR
    assert 1.4 < seconds < 2.5                           # nur die 1,5 s Ton (+ AAC-Rand)


# -------------------------------------------------------------- LocalOutput
def test_local_output_start_stop_registers_sink_and_forwards_blocks(tmp_path):
    hub = Hub()
    out = LocalOutput(hub, Config(data_dir=str(tmp_path)), stream_factory=FakeStream)
    out.start()
    out.start()                                          # idempotent
    assert out.running and hub.count == 1
    stream = FakeStream.instances[-1]
    assert stream.kwargs["samplerate"] == 48000 and stream.kwargs["channels"] == 2
    assert stream.kwargs["dtype"] == "int16"
    assert stream.kwargs["device"] is None               # leere Config = System-Standard
    hub.sinks[0].push_audio(np.full((1, 960 * 2), 1234, dtype=np.int16))
    assert (_fill(stream) == 1234).all()
    assert (_fill(stream, 480) == 0).all()               # nichts im Puffer -> Stille
    stats = out.stats()
    assert stats["blocks"] == 1 and stats["seconds"] == pytest.approx(0.02)
    assert stats["xruns"] == 0 and stats["latency"] == pytest.approx(0.01)
    assert stats["running"] and stats["buffered"] == 0.0
    _fill(stream, 960, status="input_underflow")         # Soundkarten-Stoerung zaehlen
    assert out.stats()["xruns"] == 1
    out.stop()
    assert not out.running and hub.count == 0
    assert stream.state == "closed"
    out.stop()                                           # nochmal: kein Crash


def test_local_output_uses_configured_device(tmp_path):
    hub = Hub()
    out = LocalOutput(hub, Config(data_dir=str(tmp_path), audio_device="TLLX-MOTIV"),
                      stream_factory=FakeStream)
    out.start()
    assert FakeStream.instances[-1].kwargs["device"] == "TLLX-MOTIV"
    assert out.stats()["device"] == "TLLX-MOTIV"
    out.stop()


def test_local_output_splits_and_stitches_blocks_around_odd_buffer_sizes(tmp_path):
    """20-ms-Blöcke (960 Frames) passend zu beliebigen Soundkarten-Fenstern."""
    hub = Hub()
    out = LocalOutput(hub, None, stream_factory=FakeStream)   # cfg=None -> System-Standard
    out.start()
    stream = FakeStream.instances[-1]
    block = np.zeros((1, 960 * 2), dtype=np.int16)
    block[0, 0::2] = np.arange(960, dtype=np.int16)           # L = 0..959, R = negate
    block[0, 1::2] = -np.arange(960, dtype=np.int16)
    hub.sinks[0].push_audio(block)
    first = _fill(stream, 500)
    assert (first[:, 0] == np.arange(500)).all()              # Rest bleibt zwischengespeichert
    second = _fill(stream, 470)
    assert (second[:460, 1] == -np.arange(500, 960)).all()    # Rest des Blocks
    assert (second[460:] == 0).all()                          # und darunter Stille
    assert (_fill(stream, 40) == 0).all()                     # Block war aufgebraucht
    assert out.stats()["blocks"] == 1                         # ein Block, drei Callbacks
    out.stop()


def test_local_output_turns_opaque_buffers_into_silence(tmp_path):
    hub = Hub()
    out = LocalOutput(hub, None, stream_factory=FakeStream)
    out.start()
    stream = FakeStream.instances[-1]
    hub.sinks[0].push_audio("stumpf")                         # damit kann die Ausgabe nichts anfangen
    assert (_fill(stream) == 0).all()
    assert out.stats()["blocks"] == 0                         # als Stille gezaehlt, nicht als Ton
    hub.sinks[0].push_audio(np.full((1, 960 * 2), 0.5, dtype=np.float32))
    played = _fill(stream)
    assert 16000 < played[0, 0] < 17000                       # float -1..1 -> ~32767
    out.stop()


def test_local_output_start_failure_leaves_hub_clean(tmp_path):
    def boom(**kwargs):
        raise OSError("Geraet nicht gefunden")

    hub = Hub()
    out = LocalOutput(hub, Config(data_dir=str(tmp_path)), stream_factory=boom)
    with pytest.raises(RuntimeError, match="Geraet nicht gefunden"):
        out.start()
    assert not out.running and hub.count == 0                 # Sink nicht stehen gelassen
    assert "Geraet nicht gefunden" in out.stats()["last_error"]


def test_player_streams_through_local_output_to_fake_device():
    """End-zu-End ohne Hardware: Player -> Hub -> LocalOutput (Fake-Stream)."""
    p, d, store = _make_player()
    path = d + "/tone.m4a"
    _tone(path, 300.0, 1.5)
    _store_with_track(store, "t", path)
    events: list[str] = []

    async def on_event(name, data):
        events.append(name)

    p.on_event = on_event
    out = LocalOutput(p.hub, p.cfg, stream_factory=FakeStream)

    async def run():
        out.start()
        stream = FakeStream.instances[-1]
        await p.play(store.get("t"))
        assert p.status()["peers"] == 1                # LocalOutput ist der einzige Abnehmer
        for _ in range(100):
            await asyncio.sleep(0.05)
            _fill(stream)                              # abholen wie die Soundkarte
            if p.state == "stopped" and events:
                break
        out.stop()
        await p.shutdown()

    asyncio.run(asyncio.wait_for(run(), 20))
    assert out.blocks_written > 20                     # deutlich mehr als ein paar Bloecke
    assert p.status()["peers"] == 0                    # nach out.stop() wieder abgemeldet


def test_hub_push_video_survives_several_sinks():
    """Regression: av.VideoFrame hat kein .copy() – Teil mehrerer Sinks darf
    nicht mit AttributeError sterben, sonst stirbt die Baer-Loop still."""
    hub = Hub()
    a, b = hub.new_sink(), hub.new_sink()
    frame = av.VideoFrame(32, 24, "rgb24")
    hub.push_video(frame)
    assert a.take_video() is frame
    assert b.take_video() is frame


async def test_baer_loop_pushes_frames_into_hub():
    """End-to-end durch die echte Baer-Schleife: mit zwei Sinks (App + Core)
    muessen Bilder ankommen – frueher crashte der erste Push stumm."""
    from djqwen.baer import BaerDJ

    player, _, _ = _make_player()
    probe = player.hub.new_sink()    # zweiter Sink wie der Core-JPEG-Kreis
    player.baer = BaerDJ(320, 200)
    player._baer_active = lambda: True  # noqa: SLF001
    task = asyncio.create_task(player._baer_loop())  # noqa: SLF001
    frame = None
    try:
        for _ in range(100):
            await asyncio.sleep(0.05)
            frame = probe.take_video()
            if frame is not None:
                break
    finally:
        task.cancel()
        try:
            await task
        except asyncio.CancelledError:
            pass
    assert frame is not None
