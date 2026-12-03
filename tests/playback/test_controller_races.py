"""Regressionstests aus dem Code-Review: Wettlaeufe zwischen Controller und Engine."""

import asyncio
import threading
import time

from djqwen.audio.engine import EngineSettings
from djqwen.audio.testing import make_track, tone_pcm
from djqwen.model import PlayState, VoiceClip
from djqwen.playback.controller import ControllerSettings

from conftest import FakeNarrator


def tr(name):
    return make_track(name)


def slow_load(h, delay):
    """engine.load blockiert ``delay`` s laenger (langsames Oeffnen/Puffern)."""
    real = h.engine.load
    calls = []

    def load(playable, **kw):
        calls.append(playable.track.title)
        time.sleep(delay)
        return real(playable, **kw)
    h.engine.load = load
    return calls


def slow_make_deck(h, title, delay):
    """Medium ``title`` oeffnet beim ersten Mal langsam (im Engine-Aufruf, also nach dessen
    Beginn); spaetere Aufrufe (z.B. load nach Skip) sind schnell."""
    real = h.engine._make_deck
    started = threading.Event()

    def make(playable, start_at, trim):
        if playable.track.title == title and not started.is_set():
            started.set()
            time.sleep(delay)
        return real(playable, start_at, trim)
    h.engine._make_deck = make
    return started


# ------------------------------------------------------------------ Fund 1
async def test_stop_during_slow_engine_load_stays_stopped_and_play_works(harness):
    h = await harness(["a"], seconds=5.0)
    calls = slow_load(h, 0.4)
    task = asyncio.ensure_future(h.ctl.enqueue([tr("a")]))
    await h.wait(lambda: calls)                       # engine.load laeuft
    await h.ctl.stop()
    await task
    await asyncio.sleep(0.3)
    assert h.ctl.state == PlayState.STOPPED
    assert h.ctl.current is None
    assert h.engine.state == PlayState.STOPPED
    assert [it.track.title for it in h.ctl.queue.upcoming] == ["a"]
    # Play setzt danach normal fort
    h.engine.load = type(h.engine).load.__get__(h.engine)
    await h.ctl.resume()
    assert h.ctl.state == PlayState.PLAYING and h.engine.state == PlayState.PLAYING
    assert h.ctl.current is not None and h.ctl.current.track.title == "a"


# ------------------------------------------------------------------ Fund 2
async def test_stop_while_paused_during_queue_next_never_starts_successor(harness):
    # b wird erst nach track_ending fertig materialisiert -> _run_prep committet inline
    h = await harness(["a", "b"], seconds=4.0, speed=4.0, mat_delay=0.9)
    started = slow_make_deck(h, "b", 0.8)
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(started.is_set)                     # queue_next(b) laeuft im Thread
    await h.ctl.pause()
    await h.wait(lambda: h.engine._frozen)
    await h.ctl.stop()
    await asyncio.sleep(1.2)
    assert [e.data["ref"] for e in h.of("engine.track_started")] == ["file:a"]
    assert h.engine.state == PlayState.STOPPED
    assert not h.engine.has_next and h.engine._main is None
    assert h.ctl.state == PlayState.STOPPED


async def test_skip_during_queue_next_leaves_no_orphan_successor(harness):
    # a laeuft noch, wenn queue_next(b) fertig wird (track_ending frueh dank prepare_seconds)
    # b ist der letzte Titel: kein spaeteres queue_next ueberschreibt den verwaisten Nachfolger
    h = await harness(["a", "b"], seconds=6.0, speed=4.0,
                      esettings=EngineSettings(crossfade=0.5, prepare_seconds=3.0, normalize=False),
                      mat_delay=0.9)        # b erst nach track_ending fertig -> Commit inline
    started = slow_make_deck(h, "b", 0.4)
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(started.is_set)
    await h.ctl.next()                                # Skip waehrend queue_next(b)
    await h.wait(lambda: h.played() == ["a", "b"] and h.ctl.state == PlayState.STOPPED,
                 timeout=15)
    await asyncio.sleep(0.3)
    refs = [e.data["ref"] for e in h.of("engine.track_started")]
    assert refs == ["file:a", "file:b"]
    assert h.engine.state == PlayState.STOPPED


async def test_engine_discards_queue_next_overtaken_by_stop(rig_engine):
    """Engine-seitig: ein queue_next, das vor stop() begann, wird verworfen."""
    h = rig_engine
    started = slow_make_deck(h, "b", 0.4)
    h.engine.load(h.playable("a"))
    res = {}
    t = threading.Thread(target=lambda: res.setdefault("deck", h.engine.queue_next(h.playable("b"))))
    t.start()
    started.wait(2)
    h.engine.stop(0.0)
    t.join(3)
    assert res["deck"] is None
    assert not h.engine.has_next
    time.sleep(0.3)
    assert [e.data["ref"] for e in h.of("engine.track_started")] == ["file:a"]
    assert h.engine.state == PlayState.STOPPED


# ------------------------------------------------------------------ Fund 4 + 15
async def test_short_tracks_with_default_settings_crossfade_and_narrate(harness):
    """Titel <= crossfade + prepare_seconds (Default 36 s): track_ending kommt sofort –
    auch vor ``_register``. Trotzdem Crossfade + Ansage."""
    nar = FakeNarrator(delay=0.0)
    h = await harness(["a", "b"], seconds=8.0, speed=8.0, narrator=nar,
                      esettings=EngineSettings(),
                      csettings=ControllerSettings(narrate_on_start=False, position_interval=0.1))
    real = h.engine.load

    def load(playable, **kw):                          # Thread-Rueckkehr verzoegert sich
        deck = real(playable, **kw)
        time.sleep(0.2)
        return deck
    h.engine.load = load
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(lambda: h.played() == ["a", "b"] and h.ctl.state == PlayState.STOPPED,
                 timeout=15)
    xf = [e.data["crossfade"] for e in h.of("engine.track_started")]
    assert xf[0] == 0.0 and xf[1] > 1.0               # echte Ueberblendung
    assert nar.calls == [("a", "b")]


async def test_default_settings_queue_plays_with_crossfades(harness):
    h = await harness(["a", "b", "c"], seconds=10.0, speed=10.0, esettings=EngineSettings())
    await h.ctl.enqueue([tr("a"), tr("b"), tr("c")])
    await h.wait(lambda: h.played() == ["a", "b", "c"] and h.ctl.state == PlayState.STOPPED,
                 timeout=20)
    xf = [e.data["crossfade"] for e in h.of("engine.track_started")]
    assert xf[0] == 0.0 and all(x > 1.0 for x in xf[1:])
    assert h.mat.calls == ["a", "b", "c"]


# ------------------------------------------------------------------ Fund 5
class LongNarrator(FakeNarrator):
    async def transition(self, prev, nxt, context):
        self.calls.append((prev.title if prev else None, nxt.title))
        return VoiceClip(pcm=tone_pcm([(30.0, 1500, 0.2)]), text=f"Jetzt {nxt.title}")


async def test_skip_and_stop_cancel_running_announcement(harness):
    h = await harness(["a", "b", "c"], seconds=20.0, speed=2.0, narrator=LongNarrator())
    await h.ctl.enqueue([tr("a"), tr("b"), tr("c")])
    await h.wait(lambda: h.ctl.snapshot()["dj"]["speaking"])
    await h.ctl.next()
    await h.wait(lambda: not h.ctl.snapshot()["dj"]["speaking"], timeout=1.0)
    assert h.engine._voice is None and not h.engine._voices
    await h.wait(lambda: h.engine._duck.value > 0.99, timeout=2.0)
    # Stop bricht ebenfalls ab
    h.engine.say(VoiceClip(pcm=tone_pcm([(30.0, 1500, 0.2)]), text="lang"))
    await h.wait(lambda: h.ctl.snapshot()["dj"]["speaking"])
    await h.ctl.stop()
    await h.wait(lambda: not h.ctl.snapshot()["dj"]["speaking"], timeout=1.0)


async def test_play_now_and_previous_cancel_announcement(harness):
    h = await harness(["a", "b"], seconds=20.0, speed=2.0)
    await h.ctl.enqueue([tr("a")])
    await h.wait_state("playing")
    for action in (lambda: h.ctl.play_now(tr("b")), h.ctl.previous):
        h.engine.say(VoiceClip(pcm=tone_pcm([(30.0, 1500, 0.2)]), text="lang"))
        await h.wait(lambda: h.ctl.snapshot()["dj"]["speaking"])
        await action()
        await h.wait(lambda: not h.ctl.snapshot()["dj"]["speaking"], timeout=1.0)


# ------------------------------------------------------------------ Fund 13
async def test_pause_during_loading_is_applied_after_load(harness):
    h = await harness(["a"], seconds=5.0, mat_delay=0.3)
    task = asyncio.ensure_future(h.ctl.enqueue([tr("a")]))
    await h.wait_state("loading")
    await h.ctl.pause()
    await task
    assert h.ctl.state == PlayState.PAUSED
    await asyncio.sleep(0.3)
    assert h.engine.state == PlayState.PAUSED and h.engine._frozen
    await h.ctl.resume()
    assert h.ctl.state == PlayState.PLAYING and h.engine.state == PlayState.PLAYING


async def test_pause_then_resume_during_loading_plays(harness):
    h = await harness(["a"], seconds=5.0, mat_delay=0.3)
    task = asyncio.ensure_future(h.ctl.enqueue([tr("a")]))
    await h.wait_state("loading")
    await h.ctl.pause()
    await h.ctl.resume()
    await task
    assert h.ctl.state == PlayState.PLAYING and h.engine.state == PlayState.PLAYING


# ------------------------------------------------------------------ Fund 8
class CtxNarrator(FakeNarrator):
    def __init__(self):
        super().__init__(0.0)
        self.contexts = []

    async def transition(self, prev, nxt, context):
        self.contexts.append(context)
        return await super().transition(prev, nxt, context)


async def test_narrator_gets_tracks_and_context_provider_data(harness):
    """Verlauf als Track-Objekte (neuester zuerst) + Kontext-Hook (Stimmung/Uhrzeit/...)."""
    from djqwen.dj.moderator import Moderator
    from djqwen.model import Track
    nar = CtxNarrator()
    h = await harness(["a", "b", "c"], seconds=1.5, narrator=nar)
    seen = []

    async def provider(prev, nxt):
        seen.append((prev.title if prev else None, nxt.title))
        return {"mood": {"bpm": 128, "energy": 0.7, "drops": 2}, "hour": 22,
                "next_days_since": 30}
    h.ctl.context_provider = provider
    await h.ctl.enqueue([tr("a"), tr("b"), tr("c")])
    await h.wait(lambda: h.played() == ["a", "b", "c"] and h.ctl.state == PlayState.STOPPED,
                 timeout=15)
    assert seen[0] == (None, "a") and ("b", "c") in seen
    first, last = nar.contexts[0], nar.contexts[-1]
    assert first["first"] is True and last["first"] is False
    assert all(isinstance(t, Track) for t in last["history"])
    assert [t.title for t in last["history"]] == ["a"]       # a vorbei, b laeuft noch
    assert last["hour"] == 22 and last["mood"]["bpm"] == 128
    # Der Moderator baut daraus wirklich einen Prompt mit Verlauf/Stimmung/Uhrzeit
    prompt = Moderator()._build_prompt(tr("b"), tr("c"), last, last["mood"])
    assert "Zuletzt gespielt: a" in prompt and "BPM 128" in prompt
    assert "22 Uhr" in prompt and "30 Tagen" in prompt


async def test_failing_context_provider_does_not_block_narration(harness):
    nar = CtxNarrator()
    h = await harness(["a"], seconds=1.5, narrator=nar)

    def provider(prev, nxt):
        raise RuntimeError("kaputt")
    h.ctl.context_provider = provider
    await h.ctl.enqueue([tr("a")])
    await h.wait(lambda: h.of("dj"))
    assert nar.contexts and nar.contexts[0]["first"] is True
