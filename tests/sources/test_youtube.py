"""YouTube-Source offline: yt_dlp wird per Fake-Modul gemockt.

yt-dlp wird in den ``_search_sync``/``_extract_sync``/``_download_sync``
-methoden importiert (genau dafuer ist das so geschrieben) – wir schieben ein
Fake-Modul in ``sys.modules`` und-pruefen Optionsweitergabe, Filterung,
Cache-Anbindung und den normierten Fortschritts-Hook.
"""

from __future__ import annotations

import os
import sys
import types

import pytest

from djqwen.model import MediaError, SourceKind, Track, TrackRef
from djqwen.sources import youtube as yt
from djqwen.sources.youtube import (YouTubeSettings, YouTubeSource,
                                    find_video_id)

SEARCH_ENTRIES = [
    {"id": "aaa11111111", "title": "Daft Punk - Get Lucky", "duration": 250,
     "channel": "DaftPunkVEVO"},
    {"id": "bbb22222222", "title": "Random Long Set", "duration": 5400,
     "channel": "Some Dj"},
    {"id": "ccc33333333", "title": "Get Lucky (Live)", "duration": 240,
     "channel": "Queen - Topic", "is_live": False},
    {"id": "", "title": "Ohne Id", "duration": 100},
    {"id": "ddd44444444", "title": "Live Stream", "duration": None,
     "is_live": True},
]


class FakeYoutubeDL:
    """Nur so viel yt-dlp wie die Source benutzt: extract_info,
    prepare_filename, Fortschritts-Hooks, DownloadError."""

    instances: list["FakeYoutubeDL"] = []
    search_info: dict = {}
    extract_info_result: dict = {}
    download_error: Exception | None = None
    downloaded_path: str = ""

    def __init__(self, opts: dict) -> None:
        self.opts = opts
        FakeYoutubeDL.instances.append(self)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False

    def extract_info(self, target, download=False):
        if FakeYoutubeDL.download_error is not None:
            raise FakeYoutubeDL.download_error
        if str(target).startswith("ytsearch"):
            return dict(FakeYoutubeDL.search_info)
        if download:
            for hook in self.opts.get("progress_hooks") or []:
                hook({"status": "downloading", "downloaded_bytes": 50,
                      "total_bytes": 100})
                hook({"status": "finished"})
            return {"id": "aaa11111111", "title": "Daft Punk - Get Lucky"}
        return dict(FakeYoutubeDL.extract_info_result)

    def prepare_filename(self, info):
        return FakeYoutubeDL.downloaded_path


@pytest.fixture
def fake_yt_dlp(monkeypatch):
    mod = types.ModuleType("yt_dlp")
    mod.YoutubeDL = FakeYoutubeDL
    utils = types.ModuleType("yt_dlp.utils")

    class DownloadError(Exception):
        pass
    utils.DownloadError = DownloadError
    mod.utils = utils
    monkeypatch.setitem(sys.modules, "yt_dlp", mod)
    monkeypatch.setitem(sys.modules, "yt_dlp.utils", utils)
    FakeYoutubeDL.instances = []
    FakeYoutubeDL.search_info = {"entries": [dict(e) for e in SEARCH_ENTRIES]}
    FakeYoutubeDL.extract_info_result = {}
    FakeYoutubeDL.download_error = None
    FakeYoutubeDL.downloaded_path = ""
    yield mod
    FakeYoutubeDL.instances = []


class FakeCache:
    """Erfuellt den CachePort (lookup/touch/add) im Speicher."""

    def __init__(self, hits: dict[str, str] | None = None) -> None:
        self.hits = dict(hits or {})
        self.added: list[tuple[str, str, dict]] = []
        self.touched: list[str] = []

    def lookup(self, ref: str) -> str | None:
        return self.hits.get(ref)

    def touch(self, ref: str) -> bool:
        self.touched.append(ref)
        return ref in self.hits

    def add(self, ref: str, path: str, **kw) -> str:
        self.added.append((ref, path, kw))
        self.hits[ref] = path
        return path


# ------------------------------------------------------------------ suche
async def test_search_filters_sorts_and_maps(fake_yt_dlp):
    src = YouTubeSource()
    tracks = await src.search("daft punk get lucky", limit=10)
    ids = [t.ref.id for t in tracks]
    assert "bbb22222222" not in ids  # 5400 s > max_song_seconds
    assert "ddd44444444" not in ids  # Live-Stream
    assert "''" not in "".join(ids) and "" not in ids  # Eintrag ohne Id
    assert ids[0] == "aaa11111111"  # bester Score zuerst
    assert all(t.ref.source is SourceKind.YOUTUBE for t in tracks)
    t = tracks[0]
    assert (t.artist, t.title) == ("Daft Punk", "Get Lucky")
    assert t.extra["channel"] == "DaftPunkVEVO"
    assert t.extra["url"] == "https://www.youtube.com/watch?v=aaa11111111"
    assert t.artwork_url == "https://i.ytimg.com/vi/aaa11111111/mqdefault.jpg"


async def test_search_opts_reichweite(fake_yt_dlp):
    src = YouTubeSource(YouTubeSettings(search_limit=7, cookies_file="/tmp/c.txt",
                                        player_client="tv"))
    await src.search("x", limit=7)
    opts = FakeYoutubeDL.instances[0].opts
    assert opts["cookiefile"] == "/tmp/c.txt"
    assert opts["extractor_args"] == {"youtube": {"player_client": ["tv"]}}
    assert opts["extract_flat"] == "in_playlist"
    assert opts["noplaylist"] is True


async def test_search_empty_query_und_fehler(fake_yt_dlp):
    src = YouTubeSource()
    assert await src.search("   ") == []
    import yt_dlp
    FakeYoutubeDL.download_error = yt_dlp.utils.DownloadError("boom")
    with pytest.raises(MediaError, match="yt-dlp Fehler"):
        await src.search("irgendwas")


# ------------------------------------------------------------------- get
async def test_get_extrachiert_und_foreign_none(fake_yt_dlp):
    FakeYoutubeDL.extract_info_result = {
        "id": "abc12345678", "title": "Artist - Track", "duration": 200,
        "channel": "Kanal", "thumbnail": "https://x/y.jpg"}
    src = YouTubeSource()
    track = await src.get(TrackRef(SourceKind.YOUTUBE, "abc12345678"))
    assert track is not None
    assert (track.artist, track.title) == ("Artist", "Track")
    assert track.artwork_url == "https://x/y.jpg"
    assert await src.get(TrackRef(SourceKind.JELLYFIN, "x")) is None


async def test_get_fehler_ist_none(fake_yt_dlp):
    import yt_dlp
    FakeYoutubeDL.download_error = yt_dlp.utils.DownloadError("404")
    assert await YouTubeSource().get(TrackRef(SourceKind.YOUTUBE, "x")) is None


async def test_available(fake_yt_dlp):
    assert await YouTubeSource().available() is True


# ------------------------------------------------------------ materialize
async def test_materialize_cache_hit_ohne_download(fake_yt_dlp, tmp_path):
    ref = str(TrackRef(SourceKind.YOUTUBE, "aaa11111111"))
    cache = FakeCache({ref: "/cache/song.m4a"})
    src = YouTubeSource(cache=cache)
    track = Track(ref=TrackRef(SourceKind.YOUTUBE, "aaa11111111"),
                  title="Get Lucky", artist="Daft Punk")
    p = await src.materialize(track)
    assert p.is_local and p.location == "/cache/song.m4a"
    assert FakeYoutubeDL.instances == []  # kein yt-dlp am Start
    assert cache.added == []
    assert cache.touched == [ref]          # Cache-Treffer zaehlt fuer die LRU-Reihenfolge


async def test_materialize_laed_und_gibts_an_cache(fake_yt_dlp, tmp_path):
    dest = tmp_path / "dl"
    dest.mkdir()
    final = dest / "aaa11111111.m4a"
    final.write_bytes(b"x")
    FakeYoutubeDL.downloaded_path = str(dest / "aaa11111111.unknownext")
    cache = FakeCache()
    src = YouTubeSource(YouTubeSettings(tmp_dir=str(dest)), cache=cache)
    seen: list[float] = []
    track = Track(ref=TrackRef(SourceKind.YOUTUBE, "aaa11111111"),
                  title="Get Lucky", artist="Daft Punk",
                  extra={"url": "https://youtu.be/aaa11111111"})
    p = await src.materialize(track, progress=seen.append)
    assert p.is_local and p.location == str(final)  # Endung korrigiert
    assert seen == [0.5, 1.0]  # Hook auf 0..1 normiert
    assert cache.added and cache.added[0][0] == str(track.ref)
    assert cache.added[0][2]["source"] == "youtube"
    assert dest.exists()  # eigener tmp_dir? tmp_dir gesetzt -> bleiben


async def test_materialize_laesst_datei_bei_ohne_cache(fake_yt_dlp, tmp_path):
    final = tmp_path / "aaa11111111.m4a"
    final.write_bytes(b"x")
    FakeYoutubeDL.downloaded_path = str(final)
    src = YouTubeSource()
    track = Track(ref=TrackRef(SourceKind.YOUTUBE, "aaa11111111"), title="t")
    p = await src.materialize(track)
    assert p.is_local and os.path.exists(p.location)


async def test_materialize_foreign_und_download_fehler(fake_yt_dlp):
    src = YouTubeSource()
    with pytest.raises(MediaError, match="Kein YouTube"):
        await src.materialize(Track(ref=TrackRef(SourceKind.FILE, "/x"),
                                    title="t"))
    import yt_dlp
    FakeYoutubeDL.download_error = yt_dlp.utils.DownloadError("broken")
    with pytest.raises(MediaError, match="Download fehlgeschlagen"):
        await src.materialize(Track(ref=TrackRef(SourceKind.YOUTUBE, "x"),
                                    title="t"))


async def test_materialize_keine_datei(fake_yt_dlp, tmp_path):
    FakeYoutubeDL.downloaded_path = str(tmp_path / "fehlt.m4a")
    src = YouTubeSource(YouTubeSettings(tmp_dir=str(tmp_path)))
    with pytest.raises(MediaError, match="keine Datei"):
        await src.materialize(Track(ref=TrackRef(SourceKind.YOUTUBE, "zz"),
                                    title="t"))


# ---------------------------------------------------------------- similar
async def test_similar_und_foreign_und_fehler(fake_yt_dlp):
    FakeYoutubeDL.extract_info_result = {"entries": [
        {"id": "aaa11111111", "title": "selbst", "duration": 100},
        {"id": "eee55555555", "title": "Mix Track", "duration": 100},
    ]}
    src = YouTubeSource()
    out = await src.similar(Track(ref=TrackRef(SourceKind.YOUTUBE,
                                               "aaa11111111"), title="t"))
    assert [t.ref.id for t in out] == ["eee55555555"]
    url = FakeYoutubeDL.instances[-1].opts
    assert url["noplaylist"] is False
    assert await src.similar(Track(ref=TrackRef(SourceKind.JELLYFIN, "x"),
                                   title="t")) == []
    FakeYoutubeDL.download_error = RuntimeError("boom")
    assert await src.similar(Track(ref=TrackRef(SourceKind.YOUTUBE,
                                                "aaa11111111"), title="t")) == []


# ----------------------------------------------------------------- helfer
def test_find_video_id():
    assert find_video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ") \
        == "dQw4w9WgXcQ"
    assert find_video_id("https://youtu.be/dQw4w9WgXcQ") == "dQw4w9WgXcQ"
    assert find_video_id("music video") == ""
    assert find_video_id("") == ""


def test_progress_hook_toleriert_callback_fehler(fake_yt_dlp):
    def kaputt(frac: float) -> None:
        raise RuntimeError("UI weg")
    hook = yt._make_progress_hook(kaputt)
    hook({"status": "downloading", "downloaded_bytes": 1, "total_bytes": 2})
    hook({"status": "downloading", "downloaded_bytes": 1})  # ohne total
    hook({"status": "error"})
    hook({"status": "finished"})  # darf nichts werfen


class SlowYDL(FakeYoutubeDL):
    """Download, der ~5 s laeuft und dabei regelmaessig die Fortschritts-Hooks ruft."""
    running = 0

    def extract_info(self, target, download=False):
        import time as _t
        SlowYDL.running += 1
        try:
            for i in range(250):
                for hook in self.opts.get("progress_hooks") or []:
                    hook({"status": "downloading", "downloaded_bytes": i, "total_bytes": 250})
                _t.sleep(0.02)
        finally:
            SlowYDL.running -= 1
        return {"id": "aaa11111111"}


def test_abgebrochener_download_blockiert_das_beenden_nicht(fake_yt_dlp, tmp_path):
    """Fund 9: Task-Abbruch bricht den yt-dlp-Download ab; asyncio.run wartet nicht auf
    den Download-Thread (sonst haengt SIGTERM bis zum Download-Ende)."""
    import asyncio
    import time as _t
    fake_yt_dlp.YoutubeDL = SlowYDL
    src = YouTubeSource(cache=FakeCache({}))
    track = Track(ref=TrackRef(SourceKind.YOUTUBE, "aaa11111111"), title="x")

    async def main():
        task = asyncio.ensure_future(src.materialize(track))
        await asyncio.sleep(0.2)
        assert SlowYDL.running == 1
        task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await task
    t0 = _t.monotonic()
    asyncio.run(main())
    assert _t.monotonic() - t0 < 1.5
    deadline = _t.monotonic() + 1.0
    while SlowYDL.running and _t.monotonic() < deadline:
        _t.sleep(0.02)
    assert SlowYDL.running == 0              # Thread wurde wirklich abgebrochen


async def test_abort_downloads_beendet_laufende_downloads(fake_yt_dlp, tmp_path):
    import asyncio
    fake_yt_dlp.YoutubeDL = SlowYDL
    src = YouTubeSource(cache=FakeCache({}))
    track = Track(ref=TrackRef(SourceKind.YOUTUBE, "aaa11111111"), title="x")
    task = asyncio.ensure_future(src.materialize(track))
    await asyncio.sleep(0.2)
    src.abort_downloads()
    with pytest.raises(MediaError, match="abgebrochen"):
        await asyncio.wait_for(task, 1.5)
    with pytest.raises(MediaError, match="abgebrochen"):   # danach keine neuen Downloads
        await src.materialize(track)
