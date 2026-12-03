"""Auswertungen (C6): Top-Listen, Skip-Quoten, Vernachlaessigtes, Summary."""

from __future__ import annotations

import time

import pytest

from djqwen.library.history import History
from djqwen.library.stats import Stats


@pytest.fixture
def hist(db):
    return History(db)


@pytest.fixture
def stats(db):
    return Stats(db)

DAY = 86400.0


def seed(hist):
    now = time.time()
    hist.log_ref("youtube:a", title="A", artist="Alpha", source="youtube",
                 duration=100, seconds=100, played_at=now - 40 * DAY)
    hist.log_ref("youtube:a", title="A", artist="Alpha", source="youtube",
                 duration=100, seconds=30, skipped=True, played_at=now - 5 * DAY)
    hist.log_ref("youtube:b", title="B", artist="Alpha", source="youtube",
                 duration=100, seconds=100, played_at=now - 3 * DAY)
    hist.log_ref("jellyfin:c", title="C", artist="Beta", source="jellyfin",
                 duration=100, seconds=100, played_at=now - 1 * DAY)
    hist.log_ref("youtube:d", title="D", artist="Beta", source="youtube",
                 duration=100, seconds=100, skipped=True, played_at=now - 2 * DAY)
    hist.log_ref("youtube:e", title="E", artist="  ", source="youtube",
                 duration=100, seconds=50, played_at=now - 1 * DAY)
    return now


def test_top_tracks(hist, stats):
    seed(hist)
    top = stats.top_tracks(limit=3)
    assert top[0].key == "youtube:a" and top[0].plays == 2
    assert top[0].skips == 1 and top[0].seconds == pytest.approx(130)
    assert [r.key for r in stats.top_tracks(limit=1)] == ["youtube:a"]
    # Gleichstand bei 1 Play: die spaeteste Wiedergabe zuerst (c/e vor d vor b).
    rest = [r.key for r in stats.top_tracks()[1:]]
    assert set(rest[:2]) == {"jellyfin:c", "youtube:e"} and rest[2:] == ["youtube:d", "youtube:b"]


def test_top_tracks_zeitfenster(hist, stats):
    seed(hist)
    keys = {r.key for r in stats.top_tracks(days=10)}
    assert "youtube:a" in keys and "youtube:e" in keys
    assert "jellyfin:c" in keys
    # Das 40-Tage-Fenster schliesst nur das allererste Abspielen von a aus,
    # a bleibt also mit 1 Play drin; ein kuenstlich altes Solo faellt raus:
    hist.log_ref("youtube:alt", title="ALT", artist="Old", seconds=10,
                 played_at=time.time() - 90 * DAY)
    assert "youtube:alt" not in {r.key for r in stats.top_tracks(days=10)}
    assert "youtube:alt" in {r.key for r in stats.top_tracks(days=None)}


def test_top_artists(hist, stats):
    seed(hist)
    rows = stats.top_artists()
    assert rows[0].key == "Alpha" and rows[0].plays == 3
    assert rows[1].key == "Beta" and rows[1].plays == 2
    assert all(r.key.strip() for r in rows)  # leerer Kuenstler flog raus
    assert len(stats.top_artists(limit=1)) == 1


def test_skip_rates(hist, stats):
    seed(hist)
    hist.log_ref("youtube:a", title="A", artist="Alpha", seconds=5,
                 skipped=True, played_at=time.time() - DAY)
    rates = stats.skip_rates()
    assert [r.key for r in rates] == ["youtube:a"]  # >= 2 Skips noetig
    assert rates[0].skips == 2 and rates[0].plays == 3
    # e (leerer Artist) und b bleiben draussen: zu wenige Skips.


def test_long_unheard(hist, stats):
    seed(hist)
    # a wurde zuletzt vor 5 Tagen hoerbar gespielt -> ueber 30d alt, aber
    # unter 10d Grenze: nur mit 30-Tage-Fenster (und ueberholt) im Raster.
    assert [r.key for r in stats.long_unheard(days=40)] == []
    got = stats.long_unheard(days=30)
    assert got == []  # letzter Play von a: vor 5 Tagen, nicht > 30
    hist.log_ref("youtube:alt", title="ALT", artist="Old", seconds=10,
                 played_at=time.time() - 100 * DAY)
    got = stats.long_unheard(days=30)
    assert [r.key for r in got] == ["youtube:alt"]


def test_summary(hist, stats):
    seed(hist)
    s = stats.summary()
    assert s.total_plays == 6 and s.total_skips == 2
    assert s.unique_tracks == 5
    assert s.total_seconds == pytest.approx(480)  # 100+30+100+100+100+50
    assert s.first_play and s.last_play and s.first_play < s.last_play
    t = stats.summary(days=2)
    assert t.total_plays == 2  # c, e (d genau an der Grenze draussen, b zu alt)
    assert stats.db.execute("DELETE FROM plays") == 6
    leer = stats.summary()
    assert leer.total_plays == 0 and leer.first_play is None
