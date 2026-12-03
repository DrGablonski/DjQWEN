"""Jellyfin-Client/Source/Library offline gegen eine aiohttp-Testserver.

Kein echtes Netzwerk: ``aiohttp.test_utils.TestServer`` bedient die paar
Endpunkte, die wir verwenden – inkl. Header-Pruefung (Auth), Bibliotheks-
Scoping, Codec-Fallback, InstantMix-Fallback und Play-Reporting.
"""

from __future__ import annotations

import json

import pytest
from aiohttp import web
from aiohttp.test_utils import TestServer

from djqwen.model import SourceKind, Track, TrackRef
from djqwen.sources.jellyfin import (JellyfinClient, JellyfinError,
                                     JellyfinLibrary, JellyfinSettings,
                                     JellyfinSource)

AUDIO_ITEM = {
    "Id": "t1", "Name": "Song A", "Type": "Audio", "Album": "Album X",
    "AlbumArtist": "Artist Y", "Artists": ["Artist Y"],
    "RunTimeTicks": 180 * 10_000_000, "ProductionYear": 2001,
    "Genres": ["Rock"], "PrimaryImageTag": "tag1", "AlbumId": "a1",
    "Container": "flac", "IndexNumber": 3, "ParentIndexNumber": 1,
    "NormalizationGain": -9.0,
    "MediaSources": [{"Container": "flac", "Codecs": "flac"}],
}
ALBUM_ITEM = {"Id": "a1", "Name": "Album X", "Type": "MusicAlbum",
              "AlbumArtist": "Artist Y", "ProductionYear": 2001,
              "ChildCount": 12, "PrimaryImageTag": "tagA"}
ARTIST_ITEM = {"Id": "ar1", "Name": "Artist Y", "Type": "MusicArtist"}
PLAYLIST_ITEM = {"Id": "p1", "Name": "Mix", "Type": "Playlist", "ChildCount": 2}


class Server:
    """Canned Antworten + aufzeichnen der Requests (path, query, body)."""

    def __init__(self) -> None:
        self.requests: list[tuple[str, dict, dict]] = []
        self.instant_mix_status = 200
        self.audio_items = [dict(AUDIO_ITEM)]

    def handler(self) -> web.Application:
        app = web.Application()

        async def info(_r: web.Request) -> web.Response:
            return web.json_response({"ServerName": "nas", "Version": "10.10"})

        async def virtual(_r: web.Request) -> web.Response:
            self.requests.append(("/Library/VirtualFolders", dict(_r.query), {}))
            return web.json_response([
                {"Name": "Musik", "ItemId": "lib1"},
                {"Name": "Podcasts", "ItemId": "lib2"},
            ])

        async def items(_r: web.Request) -> web.Response:
            self.requests.append(("/Items", dict(_r.query), {}))
            if _r.query.get("IncludeItemTypes") == "MusicAlbum":
                return web.json_response({"Items": [dict(ALBUM_ITEM)]})
            if _r.query.get("IncludeItemTypes") == "Playlist":
                return web.json_response({"Items": [dict(PLAYLIST_ITEM)]})
            return web.json_response({"Items": list(self.audio_items)})

        async def artists(_r: web.Request) -> web.Response:
            self.requests.append(("/Artists", dict(_r.query), {}))
            return web.json_response({"Items": [dict(ARTIST_ITEM)]})

        async def item(_r: web.Request) -> web.Response:
            item_id = _r.match_info["id"]
            self.requests.append((f"/Items/{item_id}", dict(_r.query), {}))
            if item_id == "a1":
                return web.json_response(dict(ALBUM_ITEM))
            if item_id == "p1":
                return web.json_response(dict(PLAYLIST_ITEM))
            if item_id == "t1":
                return web.json_response(dict(AUDIO_ITEM))
            if item_id == "wma":
                return web.json_response({
                    "Id": "wma", "Name": "Old", "Type": "Audio",
                    "MediaSources": [{"Container": "wma", "Codecs": "wma"}]})
            return web.json_response({}, status=404)

        async def playlist_items(_r: web.Request) -> web.Response:
            self.requests.append(
                (f"/Playlists/{_r.match_info['id']}/Items", dict(_r.query), {}))
            return web.json_response({"Items": [dict(AUDIO_ITEM)]})

        async def instant_mix(_r: web.Request) -> web.Response:
            self.requests.append(("/Items/InstantMix", dict(_r.query), {}))
            if self.instant_mix_status != 200:
                return web.json_response({"Message": "nope"},
                                         status=self.instant_mix_status)
            return web.json_response({"Items": [
                {**AUDIO_ITEM, "Id": "t2", "Name": "Song B"},
                dict(AUDIO_ITEM),  # derselbe wie die Quelle -> rausgefiltert
            ]})

        async def similar(_r: web.Request) -> web.Response:
            self.requests.append(
                (f"/Items/{_r.match_info['id']}/Similar", dict(_r.query), {}))
            return web.json_response({"Items": [
                {**AUDIO_ITEM, "Id": "t3", "Name": "Song C"}]})

        async def sessions(request: web.Request) -> web.Response:
            body = await request.json()
            self.requests.append((request.path, {}, body))
            return web.Response(status=204)

        app.router.add_get("/System/Info", info)
        app.router.add_get("/Library/VirtualFolders", virtual)
        app.router.add_get("/Items", items)
        app.router.add_get("/Artists", artists)
        app.router.add_get("/Items/InstantMix", instant_mix)
        app.router.add_get("/Items/{id}/Similar", similar)
        app.router.add_get("/Items/{id}", item)
        app.router.add_get("/Playlists/{id}/Items", playlist_items)
        app.router.add_post("/Sessions/Playing", sessions)
        app.router.add_post("/Sessions/Playing/Progress", sessions)
        app.router.add_post("/Sessions/Playing/Stopped", sessions)
        return app


@pytest.fixture
async def server():
    srv = Server()
    ts = TestServer(srv.handler())
    await ts.start_server()
    try:
        yield srv, ts
    finally:
        await ts.close()


@pytest.fixture
def srv(server):
    return server[0]


@pytest.fixture
def client(server):
    ts = server[1]
    return JellyfinClient(JellyfinSettings(url=str(ts.make_url("")), api_key="k"))


def _body_for(srv: Server, path: str) -> dict:
    for p, _q, body in srv.requests:
        if p == path and body:
            return body
    raise AssertionError(f"kein POST-Body fuer {path} aufgezeichnet")


# ---------------------------------------------------------------- transport
async def test_auth_headers_sent(client):
    captured = {}

    async def probe():
        async with client._http().get(
                client.base_url + "/System/Info",
                headers=client._headers()) as resp:
            captured["auth"] = resp.request_info.headers["Authorization"]
            captured["emby"] = resp.request_info.headers["X-Emby-Token"]
        await client.close()

    await probe()
    assert captured["auth"].startswith('MediaBrowser Client="DjQwen"')
    assert 'Token="k"' in captured["auth"]
    assert captured["emby"] == "k"


async def test_not_configured_raises():
    async with JellyfinClient(JellyfinSettings()) as c:
        with pytest.raises(JellyfinError, match="nicht konfiguriert"):
            await c.health()


async def test_unreachable_becomes_jellyfin_error():
    async with JellyfinClient(
            JellyfinSettings(url="http://127.0.0.1:9", api_key="k",
                             timeout=1.0)) as c:
        assert await c.available() is False
        with pytest.raises(JellyfinError, match="nicht erreichbar"):
            await c.health()


async def test_401_maps_to_key_error(srv, client):
    async def handler(request):
        return web.json_response({}, status=401)
    app = web.Application()
    app.router.add_get("/System/Info", handler)
    ts = TestServer(app)
    await ts.start_server()
    try:
        async with JellyfinClient(JellyfinSettings(
                url=str(ts.make_url("")), api_key="k")) as c:
            with pytest.raises(JellyfinError, match="API-Key"):
                await c.health()
    finally:
        await ts.close()


# ---------------------------------------------------------------- mapping
async def test_track_mapping(client):
    async with client:
        src = JellyfinSource(client)
        tracks = await src.search("song")
    assert len(tracks) == 1
    t = tracks[0]
    assert t.ref == TrackRef(SourceKind.JELLYFIN, "t1")
    assert (t.title, t.artist, t.album) == ("Song A", "Artist Y", "Album X")
    assert t.duration == pytest.approx(180.0)
    assert t.year == 2001 and t.genres == ("Rock",)
    # Jellyfin: NormalizationGain = -18 - LUFS (Referenz -18 LUFS wie ReplayGain 2.0)
    assert t.loudness_lufs == pytest.approx(-9.0)
    assert t.extra["album_id"] == "a1" and t.extra["container"] == "flac"
    # Kein API-Key nach aussen: relativer Pfad auf den eigenen Artwork-Proxy
    assert t.artwork_url == "/api/v1/artwork/jellyfin:t1"
    assert "ApiKey" not in json.dumps(t.to_json()) and "k" not in t.artwork_url.split(":")[-1]


async def test_library_scoping_passthrough(srv, client):
    client.settings.libraries = ("musik",)
    async with client:
        src = JellyfinSource(client)
        await src.search("song")
    virtuals = [r for r in srv.requests if r[0] == "/Library/VirtualFolders"]
    assert len(virtuals) == 1  # IDs werden gecacht
    item_calls = [r for r in srv.requests if r[0] == "/Items"]
    assert item_calls and item_calls[0][1]["ParentId"] == "lib1"


async def test_multiple_libraries_dedupe(server):
    ts = server[1]
    async def items(request):
        # beide ParentIds liefern denselben Titel -> nur einmal
        return web.json_response({"Items": [dict(AUDIO_ITEM)]})
    c = JellyfinClient(JellyfinSettings(
        url=str(ts.make_url("")), api_key="k", libraries=("Musik", "Podcasts")))
    c._lib_ids = ["lib1", "lib2"]
    async with c:
        tracks = await c.scoped("/Items", {"x": "1"}, 50)
    assert len(tracks) == 1


# ---------------------------------------------------------------- source
async def test_available_true(client):
    async with client:
        assert await JellyfinSource(client).available() is True


async def test_get_foreign_kind_is_none(client):
    async with client:
        assert await JellyfinSource(client).get(
            TrackRef(SourceKind.YOUTUBE, "abc")) is None


async def test_materialize_direct(srv, client):
    async with client:
        src = JellyfinSource(client)
        track = Track(ref=TrackRef(SourceKind.JELLYFIN, "t1"),
                      title="alt", artist="alt")
        p = await src.materialize(track)
    assert p.is_local is False
    assert "/Audio/t1/stream" in p.location
    assert "Static=true" in p.location and "AudioCodec" not in p.location
    # Schluessel im Header statt in der URL (landet sonst in PyAV-Fehlern/Logs/Events)
    assert "ApiKey" not in p.location and "api_key" not in p.location.lower()
    assert p.headers and any('Token="k"' in v or v == "k" for v in p.headers.values())
    assert p.track.title == "Song A"  # angereicherte Metadaten


async def test_materialize_transcode_for_wma(srv, client):
    async with client:
        src = JellyfinSource(client)
        track = Track(ref=TrackRef(SourceKind.JELLYFIN, "wma"), title="Old")
        p = await src.materialize(track)
    assert "Container=mp3" in p.location and "AudioCodec=mp3" in p.location
    assert "Static" not in p.location


async def test_materialize_foreign_ref_raises(client):
    async with client:
        with pytest.raises(Exception, match="Kein Jellyfin"):
            await JellyfinSource(client).materialize(
                Track(ref=TrackRef(SourceKind.YOUTUBE, "abc"), title="x"))


async def test_similar_uses_instant_mix_and_dedupes(srv, client):
    async with client:
        track = Track(ref=TrackRef(SourceKind.JELLYFIN, "t1"), title="Song A")
        out = await JellyfinSource(client).similar(track)
    assert [t.ref.id for t in out] == ["t2"]  # Quelle selbst raus


async def test_similar_falls_back_to_similar_endpoint(srv, client):
    srv.instant_mix_status = 404
    async with client:
        track = Track(ref=TrackRef(SourceKind.JELLYFIN, "t1"), title="Song A")
        out = await JellyfinSource(client).similar(track)
    assert [t.ref.id for t in out] == ["t3"]


async def test_similar_both_failing_is_empty(srv, client):
    srv.instant_mix_status = 404
    async def broken(request):
        return web.json_response({"m": 1}, status=500)
    client.settings.url = client.settings.url  # no-op
    async with client:
        c2 = client
        orig = c2.request

        async def request(method, path, params=None, body=None, allow_404=False):
            if "/Similar" in path:
                raise JellyfinError("down")
            return await orig(method, path, params, body, allow_404)
        c2.request = request  # type: ignore[method-assign]
        track = Track(ref=TrackRef(SourceKind.JELLYFIN, "t1"), title="Song A")
        out = await JellyfinSource(c2).similar(track)
    assert out == []


# ---------------------------------------------------------------- library
async def test_browse_artists_albums_playlists_are_dicts(srv, client):
    async with client:
        lib = JellyfinLibrary(client)
        artists = await lib.artists()
        albums = await lib.albums()
        playlists = await lib.playlists()
    assert artists == [{"id": "ar1", "name": "Artist Y"}]
    assert albums[0]["id"] == "a1"
    assert albums[0]["artist"] == "Artist Y"
    assert albums[0]["year"] == 2001
    assert albums[0]["track_count"] == 12
    assert albums[0]["artwork_url"] == "/api/v1/artwork/jellyfin:a1"
    assert playlists[0] == {"id": "p1", "name": "Mix", "track_count": 2}
    assert all(isinstance(x, dict) for x in artists + albums + playlists)
    assert json.dumps(albums)  # JSON-foehig


async def test_albums_filter_sends_artist_id(srv, client):
    async with client:
        await JellyfinLibrary(client).albums(artist_id="ar1")
    call = [r for r in srv.requests if r[0] == "/Items"][-1]
    assert call[1]["AlbumArtistIds"] == "ar1"


async def test_album_and_playlist_detail(srv, client):
    async with client:
        lib = JellyfinLibrary(client)
        album = await lib.album("a1")
        playlist = await lib.playlist("p1")
        missing = await lib.album("nope")
    assert album["name"] == "Album X" and album["track_count"] == 12
    assert playlist["id"] == "p1"
    assert missing is None


async def test_album_tracks_offset_limit_passthrough(srv, client):
    async with client:
        tracks = await JellyfinLibrary(client).album_tracks("a1", limit=5,
                                                            offset=10)
    assert isinstance(tracks[0], Track)
    call = [r for r in srv.requests if r[0] == "/Items"][-1]
    assert call[1]["AlbumIds"] == "a1" and call[1]["StartIndex"] == "10"
    assert call[1]["Limit"] == "5"


async def test_playlist_tracks_via_playlist_endpoint(srv, client):
    async with client:
        tracks = await JellyfinLibrary(client).playlist_tracks("p1")
    assert [t.ref.id for t in tracks] == ["t1"]
    assert any(r[0] == "/Playlists/p1/Items" for r in srv.requests)


async def test_recent_random_sort(srv, client):
    async with client:
        lib = JellyfinLibrary(client)
        await lib.recent(limit=3, offset=2)
        await lib.random(limit=4)
    calls = [r[1] for r in srv.requests if r[0] == "/Items"]
    assert any(c.get("SortBy") == "DateCreated" and c.get("StartIndex") == "2"
               for c in calls)
    assert any(c.get("SortBy") == "Random" for c in calls)


# ----------------------------------------------------------- play reporting
async def test_play_reporting_roundtrip(srv, client):
    async with client:
        lib = JellyfinLibrary(client)
        await lib.report_start("t1", position_ms=1500)
        start_body = _body_for(srv, "/Sessions/Playing")
        await lib.report_progress("t1", position_ms=9000)
        progress_body = _body_for(srv, "/Sessions/Playing/Progress")
        await lib.report_stop("t1", position_ms=10000)
        stop_body = _body_for(srv, "/Sessions/Playing/Stopped")
    assert start_body["ItemId"] == "t1"
    assert start_body["PositionTicks"] == 15_000_000  # 1.5 s
    assert progress_body["PlaySessionId"] == start_body["PlaySessionId"]
    assert stop_body["PlaySessionId"] == start_body["PlaySessionId"]
    assert stop_body["PositionTicks"] == 100_000_000


async def test_play_reporting_disabled_sends_nothing(srv, client):
    client.settings.report_play = False
    async with client:
        lib = JellyfinLibrary(client)
        await lib.report_start("t1")
        await lib.report_stop("t1")
    assert not [r for r in srv.requests if r[0].startswith("/Sessions")]


def test_gain_to_lufs_uses_minus_18_reference():
    from djqwen.sources.jellyfin import _gain_to_lufs
    assert _gain_to_lufs(4.0) == pytest.approx(-22.0)
    assert _gain_to_lufs(-6.5) == pytest.approx(-11.5)
