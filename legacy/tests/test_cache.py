"""SongCache: Dateien bleiben liegen, LRU-Aufräumen bis cache_max_mb, Pins."""
import os
import time

import pytest

from djqwen.cache import SongCache


def _make(tmp_path, name: str, size: int = 10, key: str = "") -> str:
    """Frisch 'heruntergeladene' Datei im Arbeitsordner anlegen."""
    tmp = tmp_path / "tmp"
    tmp.mkdir(exist_ok=True)
    p = tmp / name
    p.write_bytes(b"x" * size)
    return str(p)


def test_add_moves_file_into_cache_and_lookup_hits(tmp_path):
    cache = SongCache(str(tmp_path / "cache"), max_mb=0)
    src = _make(tmp_path, "youtube_abc.opus", size=100)
    path = cache.add("youtube:abc", src, title="Song", artist="Up", source="youtube")

    assert os.path.dirname(path) == cache.cache_dir   # Datei liegt jetzt im Cache
    assert not os.path.exists(src)                    # ... und nicht mehr in tmp
    assert cache.lookup("youtube:abc") == path        # Treffer ohne neuen Download
    entry = cache.find("youtube:abc")
    assert entry.title == "Song" and entry.artist == "Up"
    assert entry.source == "youtube" and entry.size == 100
    assert entry.playable
    cache.close()


def test_second_lookup_is_instant_hit(tmp_path):
    """Zweiter Abruf desselben Titels trifft den Index (kein Download nötig)."""
    cache = SongCache(str(tmp_path / "cache"))
    path = cache.add("sc:1", _make(tmp_path, "sc_1.mp3", 50), title="x")
    assert cache.lookup("sc:1") == path
    assert cache.find("sc:1").accessed_at >= 1        # Zugriff gemerkt
    cache.close()


def test_unknown_key_misses(tmp_path):
    cache = SongCache(str(tmp_path / "cache"))
    assert cache.lookup("yt:neu") is None
    assert cache.find("yt:neu") is None
    cache.close()


def test_externally_deleted_file_is_purged_from_index(tmp_path):
    cache = SongCache(str(tmp_path / "cache"))
    path = cache.add("yt:1", _make(tmp_path, "yt_1.m4a"))
    os.remove(path)
    assert cache.lookup("yt:1") is None
    assert cache.find("yt:1") is None      # Indexzeile nachgezogen
    cache.close()


def test_want_video_only_hits_real_videos(tmp_path):
    """Audio-Cache (Coverbild) trifft nicht den Video-Anspruch – und umgekehrt."""
    cache = SongCache(str(tmp_path / "cache"))
    audio = cache.add("yt:a", _make(tmp_path, "yt_a.m4a"), video=False)
    assert cache.lookup("yt:a") == audio           # Audio reicht für Audio
    assert cache.lookup("yt:a", want_video=True) is None

    video = cache.add("yt:v", _make(tmp_path, "yt_v.mkv"), video=True)
    assert cache.lookup("yt:v", want_video=True) == video
    assert cache.lookup("yt:v") == video               # Video erfüllt Audio-Anspruch
    cache.close()


def test_redownload_replaces_cached_file_keeps_pin(tmp_path):
    cache = SongCache(str(tmp_path / "cache"))
    old = cache.add("yt:1", _make(tmp_path, "yt_1.m4a", size=10))
    cache.set_pinned("yt:1", True)
    new = cache.add("yt:1", _make(tmp_path, "yt_1.m4a", size=50))
    assert new == old                                  # gleicher Zielname
    assert os.path.getsize(new) == 50                  # neue Datei gewinnt
    assert cache.find("yt:1").pinned                   # Pin bleibt erhalten
    cache.close()


def test_prune_removes_least_recently_used_up_to_limit(tmp_path):
    mb = 1024 * 1024
    cache = SongCache(str(tmp_path / "cache"), max_mb=1)
    p1 = cache.add("yt:1", _make(tmp_path, "yt_1.m4a", size=int(0.4 * mb)))
    time.sleep(1)                                      # accessed_at unterscheidbar
    p2 = cache.add("yt:2", _make(tmp_path, "yt_2.m4a", size=int(0.4 * mb)))
    time.sleep(1)
    assert cache.lookup("yt:1") == p1                  # yt:1 ist jetzt der frischeste
    p3 = cache.add("yt:3", _make(tmp_path, "yt_3.m4a", size=int(0.4 * mb)))
    # 3 x 0.4 MB ueber dem 1-MB-Limit: yt:2 (am laengsten ungenutzt) muss weichen
    assert os.path.exists(p1) and not os.path.exists(p2) and os.path.exists(p3)
    assert cache.find("yt:2") is None
    assert cache.total_bytes() == int(0.8 * mb)
    cache.close()


def test_prune_never_touches_pinned(tmp_path):
    mb = 1024 * 1024
    cache = SongCache(str(tmp_path / "cache"), max_mb=1)
    p1 = cache.add("yt:1", _make(tmp_path, "yt_1.m4a", size=int(0.4 * mb)))
    time.sleep(1)
    p2 = cache.add("yt:2", _make(tmp_path, "yt_2.m4a", size=int(0.4 * mb)))
    cache.set_pinned("yt:1", True)
    p3 = cache.add("yt:3", _make(tmp_path, "yt_3.m4a", size=int(0.4 * mb)))
    assert os.path.exists(p1)                          # Gepinntes bleibt immer liegen
    assert not os.path.exists(p2)                      # ... ungepinntes weicht zuerst
    assert os.path.exists(p3)
    # Alles gepinnt: enger geht es nicht – das Frischeste muss selbst weichen
    cache.set_pinned("yt:3", True)
    p4 = cache.add("yt:4", _make(tmp_path, "yt_4.m4a", size=int(0.4 * mb)))
    assert cache.find("yt:4") is None and not os.path.exists(p4)
    assert cache.find("yt:1") is not None and cache.find("yt:3") is not None
    cache.close()


def test_prune_runs_automatically_on_add(tmp_path):
    mb = 1024 * 1024
    cache = SongCache(str(tmp_path / "cache"), max_mb=1)
    p1 = cache.add("yt:1", _make(tmp_path, "yt_1.m4a", size=int(0.9 * mb)))
    time.sleep(1)
    p2 = cache.add("yt:2", _make(tmp_path, "yt_2.m4a", size=int(0.9 * mb)))
    assert not os.path.exists(p1)                      # Limit hielt auch ohne expliziten Aufruf
    assert cache.total_bytes() == int(0.9 * mb)
    assert cache.prune() == 0                          # nichts mehr zu tun
    cache.close()


def test_max_mb_zero_means_unlimited(tmp_path):
    mb = 1024 * 1024
    cache = SongCache(str(tmp_path / "cache"), max_mb=0)
    for i in range(3):
        cache.add(f"yt:{i}", _make(tmp_path, f"yt_{i}.m4a", size=mb))
    assert cache.prune() == 0
    assert cache.total_bytes() == 3 * mb
    cache.close()


def test_delete_single_entry(tmp_path):
    cache = SongCache(str(tmp_path / "cache"))
    path = cache.add("yt:1", _make(tmp_path, "yt_1.m4a"))
    assert cache.delete("yt:1") is True
    assert not os.path.exists(path) and cache.find("yt:1") is None
    assert cache.delete("yt:1") is False               # zweimal löschen: False
    cache.close()


def test_entries_listed_freshest_first(tmp_path):
    cache = SongCache(str(tmp_path / "cache"))
    cache.add("yt:1", _make(tmp_path, "yt_1.m4a"))
    time.sleep(1)
    cache.add("yt:2", _make(tmp_path, "yt_2.m4a"))
    assert [e.key for e in cache.entries()] == ["yt:2", "yt:1"]
    cache.close()


def test_orphans_swept_at_startup(tmp_path):
    cdir = tmp_path / "cache"
    cdir.mkdir()
    (cdir / "waise.opus").write_bytes(b"absturz")
    (cdir / "tmp").mkdir()                             # Unterordner bleibt
    (cdir / "tmp" / "part.opus.part").write_bytes(b"p")
    keep = tmp_path / "keep.opus"
    keep.write_bytes(b"ok")
    cache = SongCache(str(cdir))
    assert (cdir / "tmp").is_dir()                     # tmp-Ordner bleibt bestehen
    cache.close()

    # Echte Cache-Datei überlebt den Neustart, Waisen nicht:
    cache = SongCache(str(cdir))
    path = cache.add("yt:1", str(keep))
    cache.close()
    SongCache(str(cdir))
    assert os.path.exists(path)


def test_persist_index_across_restart(tmp_path):
    cdir = str(tmp_path / "cache")
    cache = SongCache(cdir)
    path = cache.add("yt:1", _make(tmp_path, "yt_1.m4a", size=7))
    cache.set_pinned("yt:1", True)
    cache.close()
    again = SongCache(cdir)
    entry = again.find("yt:1")
    assert entry is not None and entry.pinned and entry.size == 7
    assert again.lookup("yt:1") == path
    again.close()


def test_touch_marks_usage(tmp_path):
    cache = SongCache(str(tmp_path / "cache"))
    cache.add("yt:1", _make(tmp_path, "yt_1.m4a"))
    time.sleep(1)
    cache.add("yt:2", _make(tmp_path, "yt_2.m4a"))
    assert cache.touch("yt:1") is True
    assert [e.key for e in cache.entries()] == ["yt:1", "yt:2"]
    assert cache.touch("yt:404") is False
    cache.close()
