"""Play-Historie (C1): Loggen, letzte/Wieoft, nackte Id-Varianten, Clear."""

from __future__ import annotations

import pytest

from djqwen.library.history import History


@pytest.fixture
def history(db):
    return History(db)


def play(history, ref, *, title="T", artist="A", seconds=10.0, skipped=False,
         played_at=None):
    history.log_ref(ref, title=title, artist=artist,
                    source=ref.split(":")[0], duration=100.0,
                    seconds=seconds, skipped=skipped, played_at=played_at)


def test_log_und_recent(history):
    history.log(_track(), seconds=95.0, played_at=1000.0)
    rec = history.recent()[0]
    assert rec.ref == "youtube:abc" and rec.title == "Nightcall"
    assert rec.source == "youtube" and rec.seconds == 95.0
    assert rec.skipped is False and rec.duration == 100.0
    assert history.last_track().ref == "youtube:abc"


def test_recent_neueste_zuerst_und_offset(history):
    play(history, "youtube:a", played_at=1.0)
    play(history, "youtube:b", played_at=2.0)
    play(history, "youtube:c", played_at=3.0)
    assert [r.ref for r in history.recent()] == ["youtube:c", "youtube:b",
                                                 "youtube:a"]
    assert [r.ref for r in history.recent(limit=1, offset=1)] == ["youtube:b"]
    # ohne Skips aendert only_completed nichts
    assert len(history.recent(only_completed=True)) == 3


def test_only_completed_blendet_skips(history):
    play(history, "youtube:a", skipped=True, played_at=5.0)
    play(history, "youtube:b", played_at=4.0)
    got = history.recent(only_completed=True)
    assert [r.ref for r in got] == ["youtube:b"]


def test_seconds_negativ_wird_null(history):
    play(history, "youtube:a", seconds=-5.0)
    assert history.recent()[0].seconds == 0.0


def test_last_played_und_counts(history):
    play(history, "youtube:a", played_at=1.0)
    play(history, "youtube:a", played_at=2.0, skipped=True)
    assert history.last_played("youtube:a") == 2.0
    assert history.last_played("youtube:nie") is None
    assert history.play_count("youtube:a") == 2
    assert history.play_count("youtube:a", include_skips=False) == 1
    assert history.skip_count("youtube:a") == 1
    assert history.skip_count("youtube:nie") == 0


def test_last_played_any_nackte_id(history):
    play(history, "jellyfin:9", played_at=7.0)
    assert history.last_played_any("9") == 7.0
    assert history.last_played_any("jellyfin:9") == 7.0  # Like-Pfad trifft auch
    assert history.last_played_any("42") is None


def test_counts_any(history):
    play(history, "jellyfin:9", played_at=1.0)
    play(history, "youtube:9", played_at=2.0, skipped=True)
    play(history, "jellyfin:99", played_at=3.0)
    assert history.play_count_any("9") == 2  # beide Quellen, nicht 99
    assert history.play_count_any("9", include_skips=False) == 1
    assert history.skip_count_any("9") == 1
    assert history.skip_count_any("99") == 0


def test_any_escaped_wildcards(history):
    play(history, "file:song_1", played_at=1.0)
    assert history.play_count_any("song_1") == 1
    assert history.play_count_any("song%") == 0  # % heisst literal
    assert history.play_count_any("songX") == 0  # _ ist kein Joker


def test_clear(history):
    play(history, "youtube:a", played_at=1.0)
    play(history, "youtube:b", played_at=9.0)
    assert history.clear(before=5.0) == 1
    assert [r.ref for r in history.recent()] == ["youtube:b"]
    assert history.clear() == 1
    assert history.recent() == []
    assert history.last_track() is None


def _track():
    from djqwen.model import Track, TrackRef
    return Track(ref=TrackRef.parse("youtube:abc"), title="Nightcall",
                 artist="Kavinsky", duration=100.0)
