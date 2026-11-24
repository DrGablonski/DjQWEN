"""TrackStore im Dauer-Cache-Modell: Dateien bleiben liegen, nur Metadaten verwalten."""
import os

from djqwen.store import TrackStore


def test_release_file_keeps_cached_song(tmp_path):
    """Nach der Wiedergabe bleibt die Datei im Cache und ist sofort wieder spielbar."""
    db = str(tmp_path / "djqwen" / "db.sqlite3")
    tmp = tmp_path / "tmp"
    tmp.mkdir()
    cache = tmp_path / "cache"
    cache.mkdir()
    st = TrackStore(db, str(tmp))

    track = st.note_request("yt:1", title="T", url="u")
    f = cache / "yt_1.opus"
    f.write_bytes(b"audio")
    st.set_file("yt:1", str(f))
    assert track.playable

    st.release_file("yt:1")
    assert not track.playable              # Wiedergabe beendet
    assert f.exists()                      # ... aber die Datei bleibt im Cache
    assert os.listdir(cache) == ["yt_1.opus"]

    st.set_file("yt:1", str(f))            # naechste Wiedergabe: direkt aus dem Cache
    assert track.playable
    assert st.get("yt:1").title == "T"     # Metadaten bleiben erhalten


def test_startup_clears_tmp_but_never_the_cache(tmp_path):
    """Absturzreste im Arbeitsordner weg, fertige Cache-Dateien bleiben."""
    db = str(tmp_path / "db")
    tmp = tmp_path / "tmp"
    tmp.mkdir()
    (tmp / "half.opus.part").write_bytes(b"stumpf")
    (tmp / "left.opus").write_bytes(b"alt")
    cache_file = tmp_path / "cache"
    cache_file.mkdir()
    keep = cache_file / "yt_9.opus"
    keep.write_bytes(b"fertig")

    TrackStore(db, str(tmp))
    assert os.listdir(tmp) == []           # Arbeitsordner wird beim Start geleert
    assert keep.exists()                   # Cache-Dateien bleiben bestehen


def test_release_all_keeps_every_file(tmp_path):
    st = TrackStore(str(tmp_path / "db"), str(tmp_path / "tmp"))
    paths = []
    for i in (1, 2):
        st.note_request(f"yt:{i}", title=str(i))
        p = tmp_path / f"yt_{i}.opus"
        p.write_bytes(b"x")
        st.set_file(f"yt:{i}", str(p))
        paths.append(p)
    st.release_all()
    assert all(p.exists() for p in paths)
    assert all(not st.get(f"yt:{i}").playable for i in (1, 2))


def test_metadata_survives_reopen(tmp_path):
    db = str(tmp_path / "db")
    st = TrackStore(db, str(tmp_path / "tmp"))
    st.note_request("yt:1", title="Song", url="u", duration=10, uploader="up")
    st.close()
    st2 = TrackStore(db, str(tmp_path / "tmp"))
    t = st2.get("yt:1")
    assert t.title == "Song" and t.url == "u" and t.duration == 10
    assert not t.playable                  # ohne Download nie spielbar
