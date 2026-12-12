import asyncio
import threading

from djqwen.audio.testing import make_track
from djqwen.model import EVENT_TYPES, PlayState, RepeatMode
from djqwen.playback.controller import ControllerSettings

from conftest import FakeNarrator, FakeProvider


def tr(name):
    return make_track(name)


async def test_plays_queue_in_order_with_crossfades(harness):
    h = await harness(["a", "b", "c"])
    items = await h.ctl.enqueue([tr("a"), tr("b"), tr("c")])
    assert len({it.id for it in items}) == 3
    await h.wait(lambda: h.played() == ["a", "b", "c"] and h.ctl.state == PlayState.STOPPED)
    started = h.of("engine.track_started")
    assert [e.data["crossfade"] for e in started] == [0.0, 0.5, 0.5]   # echte Ueberblendungen
    assert [it.track.title for it in h.ctl.queue.history] == ["a", "b", "c"]
    assert h.ctl.snapshot()["track"] is None
    # nur erlaubte UI-Ereignisse (engine.* sind intern)
    ui = {e.type for e in h.events if not e.type.startswith("engine.")}
    assert ui <= EVENT_TYPES
    assert {"state", "track", "queue", "position"} <= ui
    # Vorladen: jeder Titel wurde genau einmal materialisiert
    assert h.mat.calls == ["a", "b", "c"]


async def test_snapshot_format(harness):
    h = await harness(["a"], seconds=3.0)
    await h.ctl.enqueue([tr("a")])
    await h.wait_state("playing")
    snap = h.ctl.snapshot()
    assert set(snap) == {"state", "track", "queue_item_id", "position", "duration", "volume",
                         "shuffle", "repeat", "dj_mode", "queue", "health", "dj", "bpm",
                         "cache_bytes"}
    assert snap["state"] == "playing" and snap["track"]["title"] == "a"
    assert snap["duration"] == 3.0 and snap["repeat"] == "off" and snap["volume"] == 100
    assert snap["queue"] == {"items": [], "history_len": 0}
    assert set(snap["health"]) == {"audio", "jellyfin", "llm", "tts"}
    assert snap["dj"] == {"speaking": False, "text": ""}
    await h.wait(lambda: len(h.of("position")) >= 2)
    pos = [e.data["position"] for e in h.of("position")]
    assert pos == sorted(pos)


async def test_materializer_error_skips_track_never_silence(harness):
    h = await harness(["a", "b", "c"])
    h.mat.fail.add("b")
    await h.ctl.enqueue([tr("a"), tr("b"), tr("c")])
    await h.wait(lambda: h.played() == ["a", "c"] and h.ctl.state == PlayState.STOPPED)
    errors = h.of("error")
    assert len(errors) == 1 and "b" in errors[0].data["message"]
    assert errors[0].data["where"] == "playback"
    # Uebergang a -> c war eine Ueberblendung (keine Pause dazwischen)
    assert [e.data["crossfade"] for e in h.of("engine.track_started")] == [0.0, 0.5]


async def test_first_track_fails_starts_next(harness):
    h = await harness(["a", "b"])
    h.mat.fail.add("a")
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(lambda: h.played() == ["b"])
    assert len(h.of("error")) == 1


async def test_all_tracks_fail_ends_stopped(harness):
    h = await harness(["a", "b"])
    h.mat.fail.update({"a", "b"})
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(lambda: len(h.of("error")) == 2 and h.ctl.state == PlayState.STOPPED)
    assert h.played() == []


async def test_narrator_clip_is_laid_over_transition(harness):
    nar = FakeNarrator(delay=0.05)
    h = await harness(["a", "b"], narrator=nar,
                      csettings=ControllerSettings(narrate_on_start=False, position_interval=0.1))
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(lambda: h.played() == ["a", "b"] and h.ctl.state == PlayState.STOPPED)
    assert nar.calls == [("a", "b")]
    dj = h.of("dj")
    assert [e.data["speaking"] for e in dj] == [True, False]
    assert dj[0].data["text"] == "Jetzt b"
    # Ansage beginnt mit der Ueberblendung zu b
    types = [e.type for e in h.events]
    assert types.index("engine.voice_started") > [
        i for i, e in enumerate(h.events)
        if e.type == "engine.track_started" and e.data["ref"] == "file:b"][0]


async def test_slow_narrator_times_out_transition_does_not_wait(harness):
    nar = FakeNarrator(delay=30.0)
    h = await harness(["a", "b"], narrator=nar,
                      csettings=ControllerSettings(narrator_timeout=0.2, position_interval=0.1))
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(lambda: h.played() == ["a", "b"] and h.ctl.state == PlayState.STOPPED)
    assert [e.data["crossfade"] for e in h.of("engine.track_started")] == [0.0, 0.5]
    assert h.of("dj") == []
    assert len(nar.calls) == 2           # Start-Ansage + Uebergang, beide verworfen


async def test_start_narration_intro(harness):
    nar = FakeNarrator(delay=0.0)
    h = await harness(["a"], narrator=nar)
    await h.ctl.enqueue([tr("a")])
    await h.wait(lambda: h.of("dj"))
    assert nar.calls == [(None, "a")]


async def test_dj_mode_refills_queue(harness):
    prov = FakeProvider(["d1", "d2", "d3", "d4", "d5"])
    h = await harness(["d1", "d2", "d3", "d4", "d5"], provider=prov, seconds=1.5)
    await h.ctl.set_dj_mode(True)
    await h.wait(lambda: h.played()[:4] == ["d1", "d2", "d3", "d4"], timeout=15)
    assert prov.calls >= 2
    assert all(it.origin == "dj" for it in h.ctl.queue.history)
    assert h.ctl.snapshot()["dj_mode"] is True


async def test_dj_mode_off_stops_at_end(harness):
    prov = FakeProvider(["x"])
    h = await harness(["a", "x"], provider=prov)
    await h.ctl.enqueue([tr("a")])
    await h.wait(lambda: h.ctl.state == PlayState.STOPPED and h.played() == ["a"])
    assert prov.calls == 0


async def test_queue_operations_reprepare_successor(harness):
    h = await harness(["a", "b", "c", "d"], seconds=2.5)
    await h.ctl.enqueue([tr("a"), tr("b"), tr("c")])
    await h.wait_state("playing")
    q = h.ctl.queue.upcoming
    b, c = q[0], q[1]
    assert await h.ctl.move(c.id, 0)
    assert await h.ctl.remove(b.id)
    assert not await h.ctl.remove("gibtsnicht")
    nxt = await h.ctl.play_next(tr("d"))
    assert [it.track.title for it in h.ctl.queue.upcoming] == ["d", "c"]
    assert h.of("queue")[-1].data["items"][0]["id"] == nxt.id
    await h.wait(lambda: h.played() == ["a", "d", "c"] and h.ctl.state == PlayState.STOPPED,
                 timeout=15)
    await h.ctl.enqueue([tr("a")])
    await h.wait_state("playing")
    await h.ctl.enqueue([tr("b")])
    await h.ctl.clear_queue()
    assert h.ctl.queue.upcoming == []
    await h.wait_state("stopped")
    assert h.played()[-1] == "a"


async def test_pause_resume_toggle_stop(harness):
    h = await harness(["a", "b"], seconds=4.0, speed=4.0)
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(lambda: h.ctl.snapshot()["position"] > 0.5)
    await h.ctl.pause()
    assert h.ctl.state == PlayState.PAUSED and h.engine.state == PlayState.PAUSED
    await asyncio.sleep(0.1)
    p = h.ctl.snapshot()["position"]
    await asyncio.sleep(0.2)
    assert h.ctl.snapshot()["position"] == p
    await h.ctl.toggle()
    assert h.ctl.state == PlayState.PLAYING
    await h.ctl.toggle()
    assert h.ctl.state == PlayState.PAUSED
    await h.ctl.resume()
    await h.ctl.stop()
    assert h.ctl.state == PlayState.STOPPED
    assert [it.track.title for it in h.ctl.queue.upcoming] == ["a", "b"]   # a kommt wieder zuerst
    await h.ctl.toggle()                                                   # Play nach Stop
    await h.wait(lambda: h.played() == ["a", "a"])


async def test_next_and_previous(harness):
    h = await harness(["a", "b", "c"], seconds=6.0, speed=3.0)
    await h.ctl.enqueue([tr("a"), tr("b"), tr("c")])
    await h.wait_state("playing")
    await h.ctl.next()
    await h.wait(lambda: h.played() == ["a", "b"])
    await h.wait(lambda: h.of("engine.track_finished"))
    assert h.of("engine.track_finished")[0].data["reason"] == "replaced"
    # previous kurz nach dem Start -> vorheriger Titel
    await h.ctl.previous()
    await h.wait(lambda: h.played() == ["a", "b", "a"])
    assert [it.track.title for it in h.ctl.queue.upcoming] == ["b", "c"]
    # previous nach > 3 s -> an den Anfang
    await h.wait(lambda: h.ctl.snapshot()["position"] > 3.2, timeout=10)
    await h.ctl.previous()
    await h.wait(lambda: h.ctl.snapshot()["position"] < 1.0)
    assert h.played() == ["a", "b", "a"]


async def test_next_uses_prepared_successor_crossfade(harness):
    h = await harness(["a", "b"], seconds=3.0, speed=3.0,
                      csettings=ControllerSettings(skip_crossfade=0.3, position_interval=0.1))
    await h.ctl.enqueue([tr("a"), tr("b")])
    # warten, bis b in der Engine vorgemerkt ist (track_ending)
    await h.wait(lambda: h.engine.has_next, timeout=10)
    await h.ctl.next()
    await h.wait(lambda: h.played() == ["a", "b"])
    assert h.of("engine.track_started")[1].data["crossfade"] == 0.3
    assert h.mat.calls == ["a", "b"]


async def test_next_on_last_track_stops(harness):
    h = await harness(["a"], seconds=5.0)
    await h.ctl.play_now(tr("a"))
    await h.wait_state("playing")
    await h.ctl.next()
    assert h.ctl.state == PlayState.STOPPED


async def test_play_now_replaces_current(harness):
    h = await harness(["a", "b"], seconds=5.0)
    await h.ctl.enqueue([tr("a")])
    await h.wait_state("playing")
    item = await h.ctl.play_now(tr("b"))
    assert h.ctl.current is item and h.played() == ["a", "b"]
    assert [it.track.title for it in h.ctl.queue.history] == ["a"]


async def test_repeat_one_and_shuffle_flags(harness):
    h = await harness(["a", "b"], seconds=1.5)
    await h.ctl.set_repeat(RepeatMode.ONE)
    await h.ctl.set_shuffle(True)
    assert h.ctl.snapshot()["repeat"] == "one" and h.ctl.snapshot()["shuffle"] is True
    await h.ctl.set_shuffle(False)
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(lambda: h.played()[:3] == ["a", "a", "a"], timeout=10)
    await h.ctl.set_repeat("off")
    await h.wait(lambda: "b" in h.played(), timeout=10)


async def test_repeat_all_cycles(harness):
    h = await harness(["a", "b"], seconds=1.2)
    await h.ctl.set_repeat(RepeatMode.ALL)
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait(lambda: h.played()[:5] == ["a", "b", "a", "b", "a"], timeout=15)


async def test_seek_and_volume(harness):
    h = await harness(["a"], seconds=6.0, speed=2.0)
    await h.ctl.enqueue([tr("a")])
    await h.wait_state("playing")
    await h.ctl.seek(4.0)
    await h.wait(lambda: h.ctl.snapshot()["position"] >= 4.0)
    await h.ctl.set_volume(250)
    assert h.ctl.snapshot()["volume"] == 250
    await h.ctl.set_volume(999)
    assert h.ctl.snapshot()["volume"] == 300


async def test_slow_materializer_loading_state_then_plays(harness):
    h = await harness(["a"], mat_delay=0.3)
    await h.ctl.enqueue([tr("a")])
    assert h.ctl.state == PlayState.PLAYING
    states = [e.data["state"] for e in h.of("state")]
    assert states[:2] == ["loading", "playing"]


async def test_close_no_hanging_tasks_or_threads(harness):
    before = {t.name for t in threading.enumerate()}
    h = await harness(["a", "b"], seconds=30.0, speed=1.0, narrator=FakeNarrator(delay=60))
    await h.ctl.enqueue([tr("a"), tr("b")])
    await h.wait_state("playing")
    await h.close()
    await asyncio.sleep(0.05)
    left = [t.name for t in threading.enumerate()
            if t.name.startswith("djqwen") and t.name not in before]
    assert left == []
    assert h.ctl._tasks == set()


async def test_dj_off_during_first_search_does_not_start(harness):
    started = asyncio.Event()
    release = asyncio.Event()

    class SlowProvider:
        async def next_tracks(self, *_):
            started.set()
            await release.wait()
            return [tr("a")]

    h = await harness(["a"], provider=SlowProvider())
    task = asyncio.create_task(h.ctl.set_dj_mode(True))
    await asyncio.wait_for(started.wait(), 2)
    await h.ctl.set_dj_mode(False)
    release.set()
    await task
    assert h.ctl.state == PlayState.STOPPED
    assert not h.ctl.queue.upcoming and not h.played()


async def test_empty_radio_explains_how_to_start(harness):
    h = await harness([], provider=FakeProvider([]))
    await h.ctl.set_dj_mode(True)
    assert h.provider.calls == 1
    assert "Titel" in h.of("error")[-1].data["message"]
