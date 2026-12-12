"""Resolver offline: Fake-Quellen statt Jellyfin/YouTube-Netzwerk."""

from __future__ import annotations

import asyncio

import pytest

from djqwen.model import MediaError, Playable, SourceKind, Track, TrackRef
from djqwen.sources.resolver import Resolver


def track(kind: SourceKind, ident: str, title: str = "Get Lucky",
          artist: str = "Daft Punk", **kw) -> Track:
    return Track(ref=TrackRef(kind, ident), title=title, artist=artist, **kw)


class FakeSource:
    def __init__(self, kind: SourceKind, *, hits: list[Track] | None = None,
                 error: Exception | None = None,
                 fail_times: int = 0) -> None:
        self.kind = kind
        self.hits = hits or []
        self.error = error
        self.fail_times = fail_times
        self.search_calls: list[tuple[str, int]] = []
        self.materialize_calls: list[Track] = []
        self.progress_seen: list = []

    async def available(self) -> bool:
        if self.error:
            raise self.error
        return True

    async def search(self, query: str, limit: int = 20) -> list[Track]:
        self.search_calls.append((query, limit))
        if self.error and self.fail_times <= 0:
            raise self.error
        if self.fail_times > 0:
            self.fail_times -= 1
            raise MediaError("Quelle down")
        wanted = {w for w in query.lower().split() if len(w) >= 3}
        return [t for t in self.hits
                if wanted & set((t.title + " " + t.artist).lower().split())][:limit]

    async def get(self, ref: TrackRef) -> Track | None:
        return next((t for t in self.hits if t.ref == ref), None)

    async def similar(self, t: Track, limit: int = 20) -> list[Track]:
        return self.hits[:limit]

    async def materialize(self, track: Track, progress=None) -> Playable:
        self.materialize_calls.append(track)
        if self.error:
            raise self.error
        if progress is not None:
            progress(0.5)
        await asyncio.sleep(0.01)  # echten Nebenlauf erzwingen
        self.progress_seen.append(progress)
        return Playable(track=track, location=f"{self.kind.value}://{track.ref.id}",
                        is_local=self.kind is SourceKind.YOUTUBE)


class FakeCache:
    def __init__(self, search_hits: list[Track] | None = None) -> None:
        self.search_hits = search_hits or []

    def lookup(self, ref: str) -> str | None:
        return None

    def touch(self, ref: str) -> bool:
        return False

    def add(self, ref: str, path: str, **kw) -> str:
        return path

    def search(self, query: str, limit: int = 5) -> list[Track]:
        return [t for t in self.search_hits if query.lower() in t.title.lower()][:limit]


class FakeYouTube(FakeSource):
    def __init__(self, **kw) -> None:
        cache = kw.pop("cache", None)
        super().__init__(SourceKind.YOUTUBE, **kw)
        self.cache = cache


JF_TRACK = track(SourceKind.JELLYFIN, "t1", "Get Lucky", "Daft Punk")
JF_WEAK = track(SourceKind.JELLYFIN, "t9", "Lucky Strike", "Badger")
YT_TRACK = track(SourceKind.YOUTUBE, "dQw4w9WgXcQ")
YT_TRACK.extra["score"] = 0.9


def make(jf_hits=None, yt_hits=None, *, cache=None, progress=None,
         jf_error=None, yt_error=None, settings=None) -> Resolver:
    jf = FakeSource(SourceKind.JELLYFIN, hits=jf_hits or [], error=jf_error)
    yt = FakeYouTube(hits=yt_hits or [], cache=cache, error=yt_error)
    return Resolver(jellyfin=jf, youtube=yt, settings=settings,
                    progress=progress)


# ---------------------------------------------------------------- resolve
async def test_resolve_jellyfin_schlaegt_youtube():
    r = make(jf_hits=[JF_TRACK], yt_hits=[YT_TRACK])
    assert await r.resolve("daft punk get lucky") is JF_TRACK


async def test_resolve_unterschwellig_faellt_auf_youtube():
    r = make(jf_hits=[JF_WEAK], yt_hits=[YT_TRACK])
    assert await r.resolve("daft punk get lucky") is YT_TRACK


async def test_resolve_jellyfin_fehler_ist_kein_hindernis():
    r = make(jf_hits=[], yt_hits=[YT_TRACK], jf_error=MediaError("down"))
    assert await r.resolve("get lucky") is YT_TRACK


async def test_resolve_cache_vor_youtube():
    cached = track(SourceKind.YOUTUBE, "cached1", "Get Lucky Cached")
    r = make(jf_hits=[], yt_hits=[YT_TRACK], cache=FakeCache([cached]))
    assert await r.resolve("get lucky cached") is cached


async def test_resolve_nullscore_youtube_abgelehnt():
    zero = track(SourceKind.YOUTUBE, "vid2", "Falscher Song", "Fremder")
    zero.extra["score"] = 0.0
    r = make(yt_hits=[zero])
    with pytest.raises(MediaError, match="Nichts gefunden"):
        await r.resolve("daft punk get lucky")


async def test_resolve_leer_und_nichts():
    r = make()
    with pytest.raises(MediaError, match="Leere Suchanfrage"):
        await r.resolve("  ")
    with pytest.raises(MediaError, match="Nichts gefunden"):
        await r.resolve("unbekanntes zeug")


# -------------------------------------------------------- direktverweise
async def test_resolve_direkte_refs():
    r = make(jf_hits=[JF_TRACK], yt_hits=[YT_TRACK])
    assert await r.resolve("yt:" + YT_TRACK.ref.id) is YT_TRACK
    assert await r.resolve("jellyfin:t1") is JF_TRACK
    assert await r.resolve("https://www.youtube.com/watch?v=dQw4w9WgXcQ") is YT_TRACK


async def test_resolve_direkt_nicht_aufloesbar_und_fremd_url():
    r = make()
    with pytest.raises(MediaError, match="nicht aufloesbar"):
        await r.resolve("yt:unknown")
    with pytest.raises(MediaError, match="URL"):
        await r.resolve("https://example.com/x")


async def test_resolve_dateipfad_nur_in_freigegebenen_wurzeln(tmp_path):
    """Fund 10: Pfade/``file:``-Verweise nur unter den Wurzeln der Dateiquelle; ohne
    Dateiquelle gar nicht (abspielen koennte sie ohnehin niemand)."""
    from djqwen.sources.files import FileSource, FileSourceSettings
    root = tmp_path / "musik"
    root.mkdir()
    song = root / "Song Title.mp3"
    song.write_bytes(b"ID3")
    other = tmp_path / "privat.mp3"
    other.write_bytes(b"ID3")
    r = Resolver(files=FileSource(FileSourceSettings(roots=(str(root),))))
    t = await r.resolve(str(song))
    assert t is not None and t.ref.source is SourceKind.FILE
    assert t.ref.id == str(song)
    assert (await r.resolve(f"file:{song}")).ref.id == str(song)
    with pytest.raises(MediaError):
        await r.resolve(str(other))
    with pytest.raises(MediaError):
        await r.resolve(f"file:{other}")
    with pytest.raises(MediaError, match="Nichts gefunden"):
        await r.resolve(str(root / "fehlt.mp3"))
    bare = Resolver()
    with pytest.raises(MediaError):
        await bare.resolve(str(song))
    with pytest.raises(MediaError):
        await bare.resolve(f"file:{song}")


# ------------------------------------------------------------ search_all
async def test_search_all_gruppiert_und_isoliert_fehler():
    r = make(jf_hits=[JF_TRACK], yt_hits=[YT_TRACK])
    r.sources[SourceKind.FILE] = FakeSource(SourceKind.FILE,
                                            error=MediaError("kein Verzeichnis"))
    failed = []
    out = await r.search_all("lucky", failed=failed)
    assert failed == ["file"]
    assert set(out) == {"jellyfin", "youtube", "file"}
    assert out["jellyfin"] == [JF_TRACK] and out["youtube"] == [YT_TRACK]
    assert out["file"] == []


async def test_search_all_leere_abfrage():
    r = make()
    assert await r.search_all("") == {"jellyfin": [], "youtube": []}


# ------------------------------------------------------------ get/similar
async def test_get_und_similar_und_unbekannte_quelle():
    r = make(jf_hits=[JF_TRACK])
    assert await r.get(TrackRef(SourceKind.JELLYFIN, "t1")) is JF_TRACK
    assert await r.get(TrackRef(SourceKind.FILE, "/x")) is None
    assert await r.similar(JF_TRACK) == [JF_TRACK]
    foreign = track(SourceKind.FILE, "/x")
    assert await r.similar(foreign) == []


async def test_available_sources():
    r = make(jf_hits=[])
    r.sources[SourceKind.FILE] = FakeSource(SourceKind.FILE,
                                            error=MediaError("weg"))
    assert await r.available_sources() == [SourceKind.JELLYFIN,
                                           SourceKind.YOUTUBE]


# ---------------------------------------------------------- materialize
async def test_materialize_reicht_an_quelle_durch():
    yt = FakeYouTube(hits=[YT_TRACK])
    r = Resolver(youtube=yt)
    p = await r.materialize(YT_TRACK)
    assert p.location == "youtube://dQw4w9WgXcQ" and p.is_local
    assert await r(YT_TRACK) is not None  # Materializer-Protokoll
    with pytest.raises(MediaError, match="Keine Quelle"):
        await Resolver().materialize(JF_TRACK)


async def test_materialize_coalescing_doppelter_download():
    yt = FakeYouTube(hits=[YT_TRACK])
    r = Resolver(youtube=yt)
    a, b = await asyncio.gather(r.materialize(YT_TRACK), r.materialize(YT_TRACK))
    assert len(yt.materialize_calls) == 1  # ein Lauf fuer beide
    assert a.location == b.location
    # danach darf erneut geladen werden (Task ist raus)
    await r.materialize(YT_TRACK)
    assert len(yt.materialize_calls) == 2


async def test_materialize_teilt_fehler_mit_und_traegt_nicht():
    yt = FakeYouTube(error=MediaError("yt kaputt"))
    r = Resolver(youtube=yt)
    with pytest.raises(MediaError, match="yt kaputt"):
        await r.materialize(YT_TRACK)
    assert r._pending == {}


# --------------------------------------------------------- fortgeschritt
async def test_progress_vierstellig_running_done():
    yt = FakeYouTube()
    seen: list[tuple] = []
    r = Resolver(youtube=yt, progress=lambda *a: seen.append(a))
    await r.materialize(YT_TRACK)
    ref = str(YT_TRACK.ref)
    assert seen[0] == (ref, 0.5, "running", None)
    assert seen[-1] == (ref, 1.0, "done", None)


async def test_progress_error_state():
    yt = FakeYouTube(error=MediaError("papp"))
    seen: list[tuple] = []
    r = Resolver(youtube=yt, progress=lambda *a: seen.append(a))
    with pytest.raises(MediaError):
        await r.materialize(YT_TRACK)
    assert seen[-1][0] == str(YT_TRACK.ref)
    assert seen[-1][2] == "error" and "papp" in seen[-1][3]


async def test_progress_legacy_zweistellig():
    yt = FakeYouTube()
    seen: list[tuple] = []
    r = Resolver(youtube=yt,
                 progress=lambda t, frac: seen.append((t.ref.id, frac)))
    await r.materialize(YT_TRACK)
    assert seen == [("dQw4w9WgXcQ", 0.5), ("dQw4w9WgXcQ", 1.0)]


async def test_progress_callback_fehler_kippt_nicht():
    yt = FakeYouTube()

    def kaputt(*a):
        raise RuntimeError("UI tot")
    r = Resolver(youtube=yt, progress=kaputt)
    assert (await r.materialize(YT_TRACK)).is_local
