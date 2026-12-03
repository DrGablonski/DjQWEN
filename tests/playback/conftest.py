import asyncio
import threading

import pytest

from djqwen.audio.engine import Engine, EngineSettings
from djqwen.audio.output import NullOutput
from djqwen.audio.testing import make_track, tone_pcm, write_tone
from djqwen.model import MediaError, Playable, VoiceClip
from djqwen.playback.controller import ControllerSettings, PlayerController


class FakeMaterializer:
    """Track -> Playable auf vorbereitete Tondateien; ``fail`` = Refs, die scheitern."""

    def __init__(self, files, delay=0.0):
        self.files = files
        self.fail: set[str] = set()
        self.delay = delay
        self.calls: list[str] = []

    async def __call__(self, track):
        self.calls.append(track.title)
        if self.delay:
            await asyncio.sleep(self.delay)
        if track.title in self.fail:
            raise MediaError(f"{track.title} nicht verfuegbar")
        return Playable(track=track, location=str(self.files[track.title]), is_local=True)


class FakeNarrator:
    def __init__(self, delay=0.0):
        self.delay = delay
        self.calls = []

    async def transition(self, prev, nxt, context):
        self.calls.append((prev.title if prev else None, nxt.title))
        await asyncio.sleep(self.delay)
        return VoiceClip(pcm=tone_pcm([(0.3, 1500, 0.2)]), text=f"Jetzt {nxt.title}")

    async def shout(self, current, context):
        return None


class FakeProvider:
    def __init__(self, names):
        self.names = list(names)
        self.calls = 0

    async def next_tracks(self, history, current, n=3):
        self.calls += 1
        out, self.names = self.names[:n], self.names[n:]
        return [make_track(x) for x in out]


class Harness:
    def __init__(self, tmp_path, names, *, seconds=2.0, speed=6.0, narrator=None,
                 provider=None, csettings=None, esettings=None, mat_delay=0.0):
        self.files = {}
        for i, name in enumerate(names):
            self.files[name] = write_tone(tmp_path / f"{name}.wav",
                                          [(seconds, 300 + 100 * i, 0.4)])
        self.events = []
        self._lock = threading.Lock()
        self.out = NullOutput(speed=speed)
        es = esettings or EngineSettings(crossfade=0.5, prepare_seconds=0.5, normalize=False)
        self.ctl: PlayerController | None = None
        self.engine = Engine(es, self.out, self._engine_sink)
        self.mat = FakeMaterializer(self.files, mat_delay)
        self.narrator = narrator
        self.provider = provider
        self.ctl = PlayerController(self.engine, self.mat, narrator, provider, self._sink,
                                    csettings or ControllerSettings(position_interval=0.1))

    def _engine_sink(self, ev):
        with self._lock:
            self.events.append(ev)
        if self.ctl is not None:
            self.ctl.handle_engine_event(ev)

    def _sink(self, ev):
        with self._lock:
            self.events.append(ev)

    async def start(self):
        self.engine.start()
        await self.ctl.start()
        return self

    def of(self, type_):
        with self._lock:
            return [e for e in self.events if e.type == type_]

    def played(self):
        return [e.data["track"]["title"] for e in self.of("track")]

    async def wait(self, cond, timeout=10.0):
        loop = asyncio.get_running_loop()
        end = loop.time() + timeout
        while loop.time() < end:
            if cond():
                return
            await asyncio.sleep(0.01)
        raise AssertionError("Timeout beim Warten")

    async def wait_state(self, state, timeout=10.0):
        await self.wait(lambda: self.ctl.state.value == state, timeout)

    async def close(self):
        await self.ctl.close()
        await asyncio.to_thread(self.engine.close)


@pytest.fixture
async def harness(tmp_path):
    hs = []

    async def make(names, **kw):
        h = Harness(tmp_path, names, **kw)
        hs.append(h)
        return await h.start()
    yield make
    for h in hs:
        await h.close()


class EngineRig:
    """Nur Engine + NullOutput + Tondateien (ohne Controller)."""

    def __init__(self, tmp_path, names=("a", "b"), seconds=3.0, speed=4.0, esettings=None):
        self.files = {n: write_tone(tmp_path / f"{n}.wav", [(seconds, 300 + 100 * i, 0.4)])
                      for i, n in enumerate(names)}
        self.events = []
        self._lock = threading.Lock()
        self.engine = Engine(esettings or EngineSettings(crossfade=0.5, prepare_seconds=0.5,
                                                         normalize=False),
                             NullOutput(speed=speed), self._sink)
        self.engine.start()

    def _sink(self, ev):
        with self._lock:
            self.events.append(ev)

    def of(self, type_):
        with self._lock:
            return [e for e in self.events if e.type == type_]

    def playable(self, name):
        return Playable(track=make_track(name), location=str(self.files[name]), is_local=True)


@pytest.fixture
def rig_engine(tmp_path):
    r = EngineRig(tmp_path)
    yield r
    r.engine.close()
