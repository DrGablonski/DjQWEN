"""Offline-Tests für djqwen.jellyfin: ein Fake-Jellyfin aus aiohttp.web.

Kein echtes Netzwerk: aiohttp.test_utils.TestServer bedient die paar Endpunkte,
die der Client nutzt, und zeichnet die Requests auf (Query-Parameter, Bodies,
Header), damit wir URL-Bau und Play-Meldung prüfen können.
"""

from __future__ import annotations

import pytest
from aiohttp import web
from aiohttp.test_utils import TestServer
from urllib.parse import parse_qs, urlparse

from djqwen.config import Config
from djqwen.jellyfin import JellyfinClient, JellyfinError, _tracks

API_KEY = "test-key"

ITEM_AUDIO = {"Id": "a1", "Name": "Harder, Better, Faster, Stronger",
              "Album": "Discovery", "AlbumArtist": "Daft Punk", "Artists": ["Daft Punk"],
              "RunTimeTicks": 2_285_000_000, "Type": "Audio"}  # 228,5 s
ITEM_ALBUM = {"Id": "al1", "Name": "Discovery", "AlbumArtist": "Daft Punk",
              "RunTimeTicks": 3_600_000_000, "Type": "MusicAlbum"}
ITEM_ARTIST = {"Id": "ar1", "Name": "Daft Punk", "Type": "MusicArtist"}
ITEM_PLAYLIST = {"Id": "pl1", "Name": "Road Trip", "Type": "Playlist"}


def _new_state() -> dict:
    return {"items_queries": [], "session_posts": [], "auth": [], "vf_calls": 0,
            "latest_queries": [], "artist_queries": [], "playlist_ids": [],
            "stream_queries": [], "info_fail": False}


def _make_app(state: dict) -> web.Application:
    async def info(request: web.Request) -> web.Response:
        state["auth"].append((request.headers.get("Authorization", ""),
                              request.headers.get("X-Emby-Token", "")))
        if state["info_fail"]:
            return web.Response(status=500, text="boom")
        return web.json_response({"ServerName": "Fakefin", "Version": "10.10.0"})

    async def items(request: web.Request) -> web.Response:
        state["items_queries"].append(dict(request.query))
        wanted = request.query.get("IncludeItemTypes", "")
        if wanted == "Playlist":
            data = [ITEM_PLAYLIST]
        elif wanted == "MusicAlbum":
            data = [ITEM_ALBUM]
        else:
            data = [ITEM_AUDIO, ITEM_ALBUM, ITEM_ARTIST]
        return web.json_response({"Items": data, "TotalRecordCount": len(data), "StartIndex": 0})

    async def latest(request: web.Request) -> web.Response:
        state["latest_queries"].append(dict(request.query))
        # 12.x liefert hier ein NACKTES Array – der Client muss beide Formen können.
        return web.json_response([ITEM_AUDIO])

    async def artists(request: web.Request) -> web.Response:
        state["artist_queries"].append(dict(request.query))
        data = [ITEM_ARTIST]
        return web.json_response({"Items": data, "TotalRecordCount": 1})

    async def playlist_items(request: web.Request) -> web.Response:
        state["playlist_ids"].append(request.match_info["playlistId"])
        data = [ITEM_AUDIO]
        return web.json_response({"Items": data, "TotalRecordCount": 1})

    async def stream(request: web.Request) -> web.Response:
        state["stream_queries"].append((request.match_info["itemId"], dict(request.query)))
        return web.Response(body=b"RIFFfake", content_type="audio/mpeg")

    async def session_report(request: web.Request) -> web.Response:
        state["session_posts"].append((request.path, await request.json()))
        return web.Response(status=204)

    async def virtual_folders(request: web.Request) -> web.Response:
        state["vf_calls"] += 1
        state["auth"].append((request.headers.get("Authorization", ""),
                              request.headers.get("X-Emby-Token", "")))
        return web.json_response([{"Name": "Musik", "ItemId": "lib1", "CollectionType": "musiclogs"},
                                  {"Name": "Filme", "ItemId": "lib2", "CollectionType": "movieslogs"}])

    app = web.Application()
    app.router.add_get("/System/Info", info)
    app.router.add_get("/Items", items)
    app.router.add_get("/Items/Latest", latest)
    app.router.add_get("/Artists", artists)
    app.router.add_get("/Playlists/{playlistId}/Items", playlist_items)
    app.router.add_get("/Audio/{itemId}/stream", stream)
    app.router.add_post("/Sessions/Playing", session_report)
    app.router.add_post("/Sessions/Playing/Progress", session_report)
    app.router.add_post("/Sessions/Playing/Stopped", session_report)
    app.router.add_get("/Library/VirtualFolders", virtual_folders)
    return app


@pytest.fixture
async def jf_server():
    state = _new_state()
    server = TestServer(_make_app(state))
    await server.start_server()
    yield server, state
    await server.close()


def _client(server: TestServer, **cfg_over) -> JellyfinClient:
    cfg = Config(jellyfin_url=str(server.make_url("/")), jellyfin_api_key=API_KEY, **cfg_over)
    return JellyfinClient(cfg)


# --------------------------------------------------------------- diagnose
async def test_health_and_auth(jf_server):
    server, state = jf_server
    async with _client(server) as c:
        info = await c.health()
        assert info["Version"] == "10.10.0"
        assert await c.available() is True
    auth, legacy = state["auth"][0]
    assert auth.startswith("MediaBrowser ") and f'Token="{API_KEY}"' in auth
    assert legacy == API_KEY  # Legacy-Kopf wird mitgeschickt (von 12+ ignoriert)


async def test_unconfigured_is_no_network(jf_server):
    server, _ = jf_server
    async with JellyfinClient(Config()) as c:
        assert await c.available() is False  # has_jellyfin() False -> kein Versuch
        with pytest.raises(JellyfinError, match="nicht konfiguriert"):
            await c.health()


# ------------------------------------------------------------------- suche
async def test_search_params_and_mapping(jf_server):
    server, state = jf_server
    async with _client(server) as c:
        tracks = await c.search("  daft punk  ", limit=5)
    q = state["items_queries"][0]
    assert q["searchTerm"] == "daft punk"
    assert q["IncludeItemTypes"] == "Audio,MusicAlbum,MusicArtist"
    assert q["Recursive"] == "true" and q["Limit"] == "5"
    assert "ParentId" not in q  # keine Bibliotheken konfiguriert -> unterm Strich alle
    by_type = {t.item_type: t for t in tracks}
    assert by_type["Audio"].title.startswith("Harder")
    assert by_type["Audio"].artist == "Daft Punk" and by_type["Audio"].album == "Discovery"
    assert by_type["Audio"].duration_s == pytest.approx(228.5)
    assert by_type["MusicAlbum"].album == "Discovery"      # album-Feld = eigener Name
    assert by_type["MusicArtist"].artist == "Daft Punk"
    assert await c.search("   ") == []


async def test_search_library_scoping_and_cache(jf_server):
    server, state = jf_server
    async with _client(server, jellyfin_libraries=("musik",)) as c:  # casefold-Vergleich
        await c.search("daft")
        await c.random_tracks(4)
    assert state["vf_calls"] == 1  # Bibliotheks-Ids werden gecacht
    assert state["items_queries"][0]["ParentId"] == "lib1"       # "Musik" (nicht "Filme")
    assert state["items_queries"][1]["SortBy"] == "Random"


# ------------------------------------------------------------------ browse
async def test_browse_endpoints(jf_server):
    server, state = jf_server
    async with _client(server) as c:
        artists = await c.artists(limit=10)
        albums = await c.albums_for_artist("ar1")
        songs = await c.album_tracks("al1")
        lists = await c.playlists()
        pl_songs = await c.playlist_tracks("pl1")
        recent = await c.recently_added(limit=3)
    assert artists[0].item_type == "MusicArtist" and state["artist_queries"][0]["SortBy"] == "SortName"
    assert albums[0].id == "al1" and state["items_queries"][0]["AlbumArtistIds"] == "ar1"
    assert songs[0].id == "a1" and state["items_queries"][1]["SortBy"] == "ParentIndexNumber,IndexNumber,SortName"
    assert lists[0].id == "pl1" and state["items_queries"][2]["IncludeItemTypes"] == "Playlist"
    assert state["playlist_ids"] == ["pl1"] and pl_songs[0].id == "a1"  # eigenes Playlist-Endpoint
    assert recent[0].id == "a1"  # nacktes 12.x-Antwortarray wird normalisiert
    assert state["latest_queries"][0]["IncludeItemTypes"] == "Audio"


async def test_tracks_helper_handles_both_shapes():
    assert _tracks({"Items": [ITEM_AUDIO, {"Name": "ohne Id"}]})[0].id == "a1"
    assert _tracks(None) == []
    assert _tracks([ITEM_AUDIO])[0].item_type == "Audio"


# ------------------------------------------------------------------ stream
def _stream_params(url: str) -> dict:
    parsed = urlparse(url)
    assert parsed.path == "/Audio/a1/stream"
    return {k: v[0] for k, v in parse_qs(parsed.query).items()}


async def test_stream_url_direct_vs_transcode(jf_server):
    server, _ = jf_server
    async with _client(server) as c:  # cfg-Default: prefer_direct True
        direct = _stream_params(c.stream_url("a1"))
        forced_trans = _stream_params(c.stream_url("a1", prefer_direct=False))
    assert direct["Static"] == "true" and direct["ApiKey"] == API_KEY
    assert "Container" not in direct
    assert "Static" not in forced_trans
    assert forced_trans["Container"] == "mp3" and forced_trans["AudioCodec"] == "mp3"
    assert forced_trans["AudioBitRate"] == "192000" and forced_trans["ApiKey"] == API_KEY

    async with _client(server, jellyfin_prefer_direct=False) as c:
        assert "Container" in _stream_params(c.stream_url("a1"))       # cfg gilt, wenn None
        assert _stream_params(c.stream_url("a1", prefer_direct=True)).get("Static") == "true"
    # Der Fake-Server liefert den Stream tatsächlich (ApiKey im Query genügt):
    assert await c.fetch_stream("a1") == b"RIFFfake"


# --------------------------------------------------------- play reporting
async def test_report_play_lifecycle(jf_server):
    server, state = jf_server
    async with _client(server) as c:
        await c.report_play_start("a1", 1_500)
        await c.report_play_progress("a1", 60_000)
        await c.report_play_stop("a1", 228_500)
    posts = dict((p, b) for p, b in state["session_posts"])
    start = posts["/Sessions/Playing"]
    assert start["ItemId"] == "a1" and start["PositionTicks"] == 15_000_000
    assert start["CanPlay"] is True  # 10.x-Feld, 12.x ignoriert es
    assert start["PlaySessionId"]
    assert posts["/Sessions/Playing/Progress"]["PositionTicks"] == 600_000_000
    stopped = posts["/Sessions/Playing/Stopped"]
    assert stopped["PlaySessionId"] == start["PlaySessionId"]  # eine Session pro Titel
    assert stopped["PositionTicks"] == 2_285_000_000


async def test_report_play_disabled(jf_server):
    server, state = jf_server
    async with _client(server, jellyfin_report_play=False) as c:
        await c.report_play_start("a1")
        await c.report_play_stop("a1", 1000)
    assert state["session_posts"] == []


# ------------------------------------------------------------------ fehler
async def test_connection_error(jf_server):
    cfg = Config(jellyfin_url="http://127.0.0.1:1", jellyfin_api_key=API_KEY)
    async with JellyfinClient(cfg) as c:
        with pytest.raises(JellyfinError, match="nicht erreichbar"):
            await c.health()
        assert await c.available() is False


async def test_http_500(jf_server):
    server, state = jf_server
    state["info_fail"] = True
    async with _client(server) as c:
        with pytest.raises(JellyfinError, match="HTTP 500"):
            await c.health()
