"""Dauer-Cache (C2/C3): Port-API, LRU mit Pins, Orphans, Cache-Suche."""

from __future__ import annotations

import os
import time

import pytest

from djqwen.library.cache import CacheIndex, CacheSettings
from djqwen.model import SourceKind


@pytest.fixture
def cache(db, tmp_path):
    return CacheIndex(db, CacheSettings(directory=str(tmp_path / "cachedir")))


def put(cache: CacheIndex, ref: str, *, size: int = 10, title: str = "T",
        artist: str = "A", source: str = "youtube", where: str = "/tmp"):
    """Eine Datei mit `size` Bytes erzeugen und in den Cache uebernehmen."""
    src = os.path.join(where, f"in-{ref.replace(':', '-')}.m4a")
    os.makedirs(os.path.dirname(src), exist_ok=True)
    with open(src, "wb") as fh:
        fh.write(b"x" * size)
    return cache.add(ref, src, title=title, artist=artist, source=source)


# ---------------------------------------------------------------- Port-API
def test_add_verschiebt_und_indexiert(cache):
    dest = put(cache, "youtube:abc", size=33, title="Nightcall",
               artist="Kavinsky")
    assert dest.startswith(cache.directory)
    assert os.path.isfile(dest) and os.path.getsize(dest) == 33
    assert not os.path.exists(os.path.join("/tmp", "in-youtube-abc.m4a"))
    entry = cache.get("youtube:abc")
    assert entry is not None and entry.size == 33
    assert entry.title == "Nightcall" and entry.source == "youtube"
    assert cache.total_bytes() == 33


def test_add_ueberschreibt_gleiches_ref(cache):
    put(cache, "youtube:abc", size=10)
    dest = put(cache, "youtube:abc", size=99)
    assert cache.get("youtube:abc").size == 99
    assert cache.total_bytes() == 99
    assert cache.dest_path("youtube:abc") == dest  # gleicher Name


def test_add_datei_fehlt(cache):
    with pytest.raises(FileNotFoundError):
        cache.add("youtube:x", "/gibt/es/nicht.m4a")


def test_lookup_tot_faellt_raus(cache):
    dest = put(cache, "youtube:abc")
    assert cache.lookup("youtube:abc") == dest
    os.remove(dest)
    assert cache.lookup("youtube:abc") is None
    assert cache.get("youtube:abc") is None  # toter Eintrag flog raus


def test_touch_und_pinned(cache):
    put(cache, "youtube:abc")
    old = cache.get("youtube:abc").last_used
    time.sleep(0.01)
    assert cache.touch("youtube:abc") is True
    assert cache.get("youtube:abc").last_used > old
    assert cache.touch("youtube:unbekannt") is False
    assert cache.set_pinned("youtube:abc", True) is True
    assert cache.get("youtube:abc").pinned is True
    assert cache.set_pinned("youtube:unbekannt", True) is False


def test_delete_respektiert_pin(cache):
    dest = put(cache, "youtube:abc")
    assert cache.delete("youtube:irgendwas") is False
    cache.set_pinned("youtube:abc", True)
    assert cache.delete("youtube:abc") is False  # Pin heiligt
    assert cache.delete("youtube:abc", force=True) is True
    assert not os.path.exists(dest) and cache.get("youtube:abc") is None


def test_cacheport_protokoll(cache):
    from typing import runtime_checkable
    from djqwen.sources.youtube import CachePort
    assert isinstance(CachePort, type(runtime_checkable(CachePort)))  # Protocol
    for meth in ("lookup", "touch", "add"):
        assert callable(getattr(cache, meth))


def test_dest_name_haertet(cache):
    p = cache.dest_path("youtube:dQw4w9WgXcQ")
    b = os.path.basename(p)
    assert b.startswith("youtube_dQw4w9WgXcQ") and b.endswith(".m4a")
    lang = cache.dest_path("youtube:" + "x" * 300)
    assert len(os.path.basename(lang)) <= 124  # 120 + Endung
    assert cache.dest_path("youtube:" + "x" * 300) == lang  # deterministisch
    assert cache.dest_path("file:/musik/song.flac", "/tmp/x.flac").endswith(".flac")
    # gleicher Name, wenn bereits im Cache-Verzeichnis: Umbenennen entf.


# ------------------------------------------------------------------- LRU
def test_prune_lru_behaelt_pins(cache):
    db = cache.db
    for i, ref in enumerate(("youtube:a", "youtube:b", "youtube:c", "youtube:p")):
        put(cache, ref, size=100)
        db.execute("UPDATE cache_entries SET last_used = ? WHERE ref = ?",
                   (1000.0 + i, ref))
    cache.set_pinned("youtube:p", True)
    db.execute("UPDATE cache_entries SET last_used = 1 WHERE ref = 'youtube:p'")
    pa, pb = cache.get("youtube:a").path, cache.get("youtube:b").path
    deleted = cache.prune(target_bytes=250)
    assert deleted == [pa, pb]
    assert cache.total_bytes() <= 250
    refs = {e.ref for e in cache.entries()}
    assert refs == {"youtube:c", "youtube:p"}  # a amaelteste, b naechste, Pin heilig
    assert cache.prune(target_bytes=0) == []  # 0 = kein Aufräumen
    assert cache.prune() == []  # 20 GiB > 200 -> nichts zu tun


def test_prune_knappe_pins(cache):
    put(cache, "youtube:p", size=100)
    cache.set_pinned("youtube:p", True)
    assert cache.prune(target_bytes=10) == []  # alles gepinnt -> Pin heilig
    assert cache.total_bytes() == 100


# --------------------------------------------------------------- Orphans
def test_sweep_orphans(cache):
    put(cache, "youtube:abc")
    orphan = os.path.join(cache.directory, "halbfertig.ytdl")
    open(orphan, "w").close()
    ordner = os.path.join(cache.directory, "unterordner")
    os.mkdir(ordner)
    removed = cache.sweep_orphans()
    assert removed == [orphan]
    assert not os.path.exists(orphan)
    assert os.path.isdir(ordner)  # Ordner bleiben liegen
    assert os.path.isfile(cache.lookup("youtube:abc"))


# --------------------------------------------------------------- Suche
def test_search_und_track_for_ref(cache):
    put(cache, "youtube:a1", title="Nightcall", artist="Kavinsky",
        source="youtube")
    put(cache, "youtube:a2", title="Dead Things", artist="Kavinsky",
        source="youtube")
    put(cache, "jellyfin:9", title="Night Visions", artist="Other",
        source="jellyfin")
    hits = cache.search("nightcall")
    assert [t.ref.id for t in hits] == ["a1"]
    t = hits[0]
    assert t.ref.source is SourceKind.YOUTUBE
    assert t.extra["cached"] is True and os.path.isfile(t.extra["path"])
    hits2 = cache.search("kavinsky night")  # AND ueber Titel/Artist
    assert [x.ref.id for x in hits2] == ["a1"]
    assert cache.search("kavinsky visions") == []
    assert len(cache.search("kavinsky")) == 2
    assert cache.search("%") == []  # Wildcard escapet
    t2 = cache.track_for_ref("jellyfin:9")
    assert t2 is not None and t2.ref.source is SourceKind.JELLYFIN
    assert cache.track_for_ref("youtube:unbekannt") is None


async def test_cache_hit_beim_abspielen_aktualisiert_lru(cache, tmp_path):
    """Fund 6: ein aus dem Cache gespielter Titel darf beim Aufraeumen nicht zuerst fliegen
    (LRU = zuletzt benutzt, nicht Download-Reihenfolge)."""
    from djqwen.model import Track, TrackRef
    from djqwen.sources.youtube import YouTubeSource
    put(cache, "youtube:alt11111111", size=100, where=str(tmp_path))
    time.sleep(0.01)
    put(cache, "youtube:neu22222222", size=100, where=str(tmp_path))
    time.sleep(0.01)
    src = YouTubeSource(cache=cache)
    p = await src.materialize(Track(ref=TrackRef(SourceKind.YOUTUBE, "alt11111111"), title="x"))
    assert p.is_local
    deleted = cache.prune(target_bytes=150)
    assert len(deleted) == 1 and "neu22222222" in deleted[0]
    assert cache.get("youtube:alt11111111") is not None
