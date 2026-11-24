"""Playlists, Favoriten und Statistiken im SQLite-Speicher (ohne Netzwerk).

Die Matrix-Tests des Vorbilds (Call-Pflicht, Auto-Verlassen, Bot-Kommandos)
sind entfallen – DjQwen steuert alles über GUI, API und später LLM-Werkzeuge.
"""
from djqwen.store import TrackStore


def test_store_playlist_roundtrip(tmp_path):
    st = TrackStore(str(tmp_path / "db"), str(tmp_path / "tmp"))
    assert st.playlist_create("Chill", "@a:x")
    assert not st.playlist_create("chill", "@b:x")        # Name ohne Gross/Klein eindeutig
    for k in ("yt:1", "yt:2", "yt:3"):
        st.note_request(k, title=k)
        assert st.playlist_add("CHILL", k)
    assert st.playlist_keys("chill") == ["yt:1", "yt:2", "yt:3"]
    assert st.playlist_remove("chill", 2) == "yt:2"
    assert st.playlist_remove("chill", 9) is None
    assert st.playlist_keys("chill") == ["yt:1", "yt:3"]
    assert st.playlist_list() == [("Chill", 2)]
    assert st.playlist_delete("chill")
    assert st.playlist_keys("chill") is None and st.playlist_list() == []
    assert not st.playlist_add("chill", "yt:1")


def test_store_playlist_survives_reopen(tmp_path):
    db = str(tmp_path / "db")
    st = TrackStore(db, str(tmp_path / "tmp"))
    st.playlist_create("a")
    st.playlist_add("a", "yt:1")
    st.close()
    assert TrackStore(db, str(tmp_path / "tmp")).playlist_keys("a") == ["yt:1"]


def test_store_favorites_and_stats(tmp_path):
    st = TrackStore(str(tmp_path / "db"), str(tmp_path / "tmp"))
    assert st.fav_add("@A:x", "yt:1") and not st.fav_add("@a:x", "yt:1")   # pro Nutzer, ohne Gross/Klein
    st.fav_add("@a:x", "yt:2")
    st.fav_add("@b:x", "yt:2")
    assert st.fav_keys("@a:x") == ["yt:1", "yt:2"] and st.fav_keys("@b:x") == ["yt:2"]
    assert st.fav_remove("@a:x", 1) == "yt:1" and st.fav_remove("@a:x", 5) is None
    for k, u, s in (("yt:1", "@a:x", 60), ("yt:1", "@b:x", 60), ("yt:2", "@a:x", 180)):
        st.play_log(k, u, s)
    assert st.top_tracks(5) == [("yt:1", 2), ("yt:2", 1)]
    assert st.top_listeners(5)[0] == ("@a:x", 2, 240.0)
