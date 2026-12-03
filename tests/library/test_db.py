"""Offline-Tests für djqwen.library.db (WP2)."""

from __future__ import annotations

import pytest

from djqwen.library.db import MIGRATIONS, Database, source_kind_from_value
from djqwen.model import SourceKind, Track, TrackRef


def make(ref: str = "youtube:abc", title: str = "Nightcall",
         artist: str = "Kavinsky", **kw) -> Track:
    return Track(ref=TrackRef.parse(ref), title=title, artist=artist, **kw)


def test_track_roundtrip(db):
    t = make(album="Outblue", duration=255.5, artwork_url="http://x/a.jpg",
             year=2013, genres=("Synthwave", "Electronic"),
             loudness_lufs=-14.2, extra={"album_id": "A1"})
    db.save_track(t)
    got = db.get_track(str(t.ref))
    assert got is not None
    assert got.ref == t.ref
    assert got.title == "Nightcall" and got.artist == "Kavinsky"
    assert got.album == "Outblue" and got.year == 2013
    assert got.genres == ("Synthwave", "Electronic")
    assert got.loudness_lufs == pytest.approx(-14.2)
    assert got.extra == {"album_id": "A1"}


def test_get_track_unknown(db):
    assert db.get_track("jellyfin:gv2r30SlCfIM") is None


def test_save_track_overwrites(db):
    db.save_track(make(title="Alt"))
    db.save_track(make(title="Neu"))
    assert db.get_track("youtube:abc").title == "Neu"
    assert db.query_one("SELECT COUNT(*) AS n FROM tracks")["n"] == 1


def test_search_tracks_words(db):
    db.save_track(make("youtube:a", title="Nightcall", artist="Kavinsky"))
    db.save_track(make("youtube:b", title="100% Love", artist="Oans"))
    assert [t.title for t in db.search_tracks("nightcall kavinsky")] == ["Nightcall"]
    assert db.search_tracks("nightcall fremd") == []
    assert db.search_tracks("") == []


def test_search_tracks_escapes_like_wildcards(db):
    db.save_track(make("youtube:a", title="100% Love", artist="Oans"))
    db.save_track(make("youtube:b", title="xLyricsy", artist="Oans"))
    assert [t.title for t in db.search_tracks("100%")] == ["100% Love"]
    assert db.search_tracks("xLyricsy") and db.search_tracks("x%y") == []


def test_track_refs_for_artist(db):
    db.save_track(make("youtube:x", artist="Kavinsky"))
    db.save_track(make("youtube:y", artist="Other"))
    assert db.track_refs_for_artist("kav") == ["youtube:x"]
    assert db.track_refs_for_artist("xyz") == []


def test_settings_roundtrip(db):
    assert db.get_setting("feHLT", default=7) == 7
    db.set_setting("x", {"a": [1, 2]})
    assert db.get_setting("x") == {"a": [1, 2]}
    db.set_setting("y", True)
    assert db.get_setting("y") is True
    db.set_setting("y", "text")
    assert db.all_settings() == {"x": {"a": [1, 2]}, "y": "text"}


def test_queue_state_roundtrip(db):
    assert db.load_queue_state() is None
    db.save_queue_state({"items": [{"id": "1"}], "pos": 3})
    assert db.load_queue_state() == {"items": [{"id": "1"}], "pos": 3}
    db.save_queue_state({"items": []})
    assert db.load_queue_state() == {"items": []}
    db.clear_queue_state()
    assert db.load_queue_state() is None


def test_migrations_idempotent_and_data_survives(tmp_path):
    path = str(tmp_path / "bib.db")
    db = Database(path)
    db.save_track(make())
    db.close()
    again = Database(path)
    try:
        assert again.get_track("youtube:abc") is not None
        row = again.query_one("PRAGMA user_version")
        assert int(row[0]) == len(MIGRATIONS)
    finally:
        again.close()


def test_source_kind_from_value():
    assert source_kind_from_value("jellyfin") is SourceKind.JELLYFIN
    assert source_kind_from_value("youtube") is SourceKind.YOUTUBE
    assert source_kind_from_value("file") is SourceKind.FILE
    assert source_kind_from_value("revolvyx") is None
    assert source_kind_from_value("") is None


def test_migration_scrubs_leaked_jellyfin_keys(tmp_path):
    """Alte Datenbanken enthalten Jellyfin-artwork_url mit ApiKey (Track-Payload, Spalte,
    gespeicherte Queue) – die Wanderung ersetzt sie durch den Proxy-Pfad."""
    import json
    import sqlite3
    path = tmp_path / "alt.db"
    db = Database(str(path))
    leaked = "http://nas:8096/Items/a1/Images/Primary?ApiKey=geheim&maxWidth=800"
    db.save_track(make("jellyfin:t1", artwork_url=leaked))
    db.save_track(make("youtube:abc", artwork_url="https://i.ytimg.com/vi/abc/hq.jpg"))
    db.save_queue_state({"current": {"track": make("jellyfin:t1", artwork_url=leaked).to_json()},
                         "items": [{"track": make("jellyfin:t2", artwork_url=leaked).to_json()}]})
    db.close()
    con = sqlite3.connect(path)          # auf Schema 1 zuruecksetzen (Stand vor dem Fix)
    con.execute("PRAGMA user_version = 1")
    con.commit()
    con.close()
    db = Database(str(path))
    try:
        dump = "\n".join(str(tuple(r)) for t in ("tracks", "queue_state")
                         for r in db.query(f"SELECT * FROM {t}"))
        assert "geheim" not in dump
        assert db.get_track("jellyfin:t1").artwork_url == "/api/v1/artwork/jellyfin:t1"
        assert db.get_track("youtube:abc").artwork_url == "https://i.ytimg.com/vi/abc/hq.jpg"
        st = db.load_queue_state()
        assert st["current"]["track"]["artwork_url"] == "/api/v1/artwork/jellyfin:t1"
        assert st["items"][0]["track"]["artwork_url"] == "/api/v1/artwork/jellyfin:t2"
        assert json.dumps(st)
    finally:
        db.close()
