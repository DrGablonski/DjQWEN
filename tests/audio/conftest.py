import threading
import time

import pytest

from djqwen.audio.engine import Engine, EngineSettings
from djqwen.audio.output import NullOutput


@pytest.fixture
def tones(tmp_path):
    """Fabrik: tones("name", [(sek, hz, amp), ...], codec=...) -> Pfad."""
    from djqwen.audio.testing import write_tone

    def make(name, segments, codec="pcm_f32le", ext="wav"):
        return write_tone(tmp_path / f"{name}.{ext}", segments, codec=codec)
    return make


class Rig:
    """Engine + NullOutput + gesammelte Ereignisse."""

    def __init__(self, settings=None, speed=None, tap=None):
        self.events = []
        self._lock = threading.Lock()
        self.out = NullOutput(speed=speed, record=True)
        self.engine = Engine(settings or EngineSettings(), self.out, self._sink, tap)
        self.engine.start()

    def _sink(self, ev):
        with self._lock:
            self.events.append(ev)

    def types(self):
        with self._lock:
            return [e.type for e in self.events]

    def of(self, type_):
        with self._lock:
            return [e for e in self.events if e.type == type_]

    def wait(self, cond, timeout=10.0):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if cond():
                return True
            time.sleep(0.005)
        raise AssertionError("Timeout beim Warten")

    def wait_stopped(self, timeout=10.0):
        self.wait(lambda: self.engine.state.value == "stopped"
                  and any(e.data.get("reason") == "eof" for e in self.of("engine.track_finished")),
                  timeout)
        time.sleep(0.05)

    def close(self):
        self.engine.close()


@pytest.fixture
def rig():
    rigs = []

    def make(**kw):
        r = Rig(**kw)
        rigs.append(r)
        return r
    yield make
    for r in rigs:
        r.close()
