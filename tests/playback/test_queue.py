import random

from djqwen.audio.testing import make_track
from djqwen.model import RepeatMode
from djqwen.playback.queue import PlayQueue


def tracks(*names):
    return [make_track(n) for n in names]


def titles(items):
    return [it.track.title for it in items]


def test_add_remove_move_clear():
    q = PlayQueue()
    a, b, c = q.add(tracks("a", "b", "c"))
    assert len({a.id, b.id, c.id}) == 3 and a.origin == "user"
    (d,) = q.add(tracks("d"), "dj", index=0)
    assert titles(q.upcoming) == ["d", "a", "b", "c"] and d.origin == "dj"
    assert q.move(c.id, 1) and titles(q.upcoming) == ["d", "c", "a", "b"]
    assert q.move(d.id, 99) and titles(q.upcoming) == ["c", "a", "b", "d"]
    assert q.remove(a.id) is a and q.remove("nope") is None
    assert not q.move("nope", 0)
    q.clear()
    assert q.upcoming == []
    assert q.to_json() == {"items": [], "history_len": 0}


def test_peek_take_and_history():
    q = PlayQueue(history_limit=3)
    items = q.add(tracks("a", "b", "c", "d", "e"))
    nxt = q.peek_next(None)
    assert nxt is items[0]
    q.take(nxt)
    for it in items:
        q.push_history(it)
    assert titles(q.history) == ["c", "d", "e"]          # begrenzt
    q.push_history(items[-1])                            # doppelt hintereinander -> einmal
    assert len(q.history) == 3
    assert q.pop_history() is items[-1]


def test_shuffle_pick_is_stable_until_taken():
    q = PlayQueue(rng=random.Random(4))
    q.add(tracks(*"abcdefgh"))
    q.set_shuffle(True)
    first = q.peek_next(None)
    assert all(q.peek_next(None) is first for _ in range(5))
    q.take(first)
    seen = {first.track.title}
    while q.upcoming:
        it = q.peek_next(None)
        q.take(it)
        seen.add(it.track.title)
    assert seen == set("abcdefgh")
    # gemerkte Wahl entfernt -> neue Wahl
    q.add(tracks("x", "y"))
    pick = q.peek_next(None)
    q.remove(pick.id)
    assert q.peek_next(None) is not pick


def test_repeat_one_and_all():
    q = PlayQueue()
    a, b = q.add(tracks("a", "b"))
    q.set_repeat(RepeatMode.ONE)
    assert q.peek_next(a) is a                       # automatisch: derselbe
    assert q.peek_next(a, auto=False) is a           # a ist noch in upcoming (nicht genommen)
    q.take(a)
    assert q.peek_next(a, auto=False) is b           # Nutzer drueckt Weiter
    q.set_repeat(RepeatMode.ALL)
    q.push_history(a)
    q.take(b)
    q.push_history(b)
    nxt = q.peek_next(b)                             # Queue leer -> Durchlauf von vorn
    assert titles(q.upcoming) == ["a", "b"] and nxt.track.title == "a"
    assert nxt.id != a.id                            # neue Eintraege mit neuen IDs
    q.set_repeat(RepeatMode.OFF)
    q.clear()
    assert q.peek_next(b) is None


def test_repeat_all_keeps_order_over_rounds():
    q = PlayQueue()
    q.set_repeat(RepeatMode.ALL)
    q.add(tracks("a", "b", "c"))
    cur = None
    order = []
    for _ in range(9):
        nxt = q.peek_next(cur)
        q.take(nxt)
        if cur is not None:
            q.push_history(cur)
        cur = nxt
        order.append(cur.track.title)
    assert order == list("abcabcabc")
