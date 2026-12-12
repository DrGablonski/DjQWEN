"""REST-Endpunkte unter ``/api/v1`` (Routentabelle: tests/test_contracts.py)."""

from __future__ import annotations

import asyncio
import json
import logging
import math
from typing import Any

from aiohttp import web

from djqwen.app import Core, CoreError
from djqwen.library.playlists import DuplicateName
from djqwen.model import MediaError, Track

from .keys import ARTWORK_KEY, CORE_KEY

log = logging.getLogger(__name__)

API = "/api/v1"
PLAYER_ACTIONS = ("play", "pause", "toggle", "next", "previous", "stop")


# --------------------------------------------------------------------------- Helfer
def _core(request: web.Request) -> Core:
    return request.app[CORE_KEY]


async def _body(request: web.Request) -> dict[str, Any]:
    if not request.can_read_body:
        return {}
    try:
        data = await request.json(loads=json.loads)
    except (json.JSONDecodeError, UnicodeDecodeError):
        raise CoreError("Ungueltiges JSON", "bad_json") from None
    if data is None:
        return {}
    if not isinstance(data, dict):
        raise CoreError("JSON-Objekt erwartet", "bad_json")
    return data


def _int_q(request: web.Request, name: str, default: int, lo: int = 0, hi: int = 1000) -> int:
    raw = request.query.get(name)
    if raw is None or raw == "":
        return default
    try:
        return max(lo, min(hi, int(raw)))
    except ValueError:
        raise CoreError(f"{name} muss eine Zahl sein", "bad_request") from None


def _num(body: dict, key: str) -> float:
    val = body.get(key)
    if isinstance(val, bool) or not isinstance(val, (int, float)):
        raise CoreError(f"{key} (Zahl) fehlt", "bad_request")
    if not math.isfinite(val):           # json.loads akzeptiert NaN/Infinity
        raise CoreError(f"{key} muss eine endliche Zahl sein", "bad_request")
    return float(val)


def _opt_bool(body: dict, key: str) -> bool | None:
    val = body.get(key)
    if val is None:
        return None
    if not isinstance(val, bool):
        raise CoreError(f"{key} muss true/false sein", "bad_request")
    return val


def _tracks(tracks: list[Track]) -> list[dict]:
    return [t.to_json() for t in tracks]


def _state(request: web.Request) -> web.Response:
    return web.json_response(_core(request).snapshot())


def _queue(request: web.Request) -> web.Response:
    ctl = _core(request).controller
    assert ctl is not None
    return web.json_response(ctl.queue.to_json())


def _jellyfin(request: web.Request):
    lib = _core(request).jellyfin_library
    if lib is None:
        raise CoreError("Jellyfin ist nicht konfiguriert.", "jellyfin_disabled", 503)
    return lib


async def _jf_call(coro):
    try:
        return await coro
    except MediaError as exc:
        raise CoreError(str(exc), "jellyfin_error", 502) from None


# --------------------------------------------------------------------------- Player
async def get_state(request: web.Request) -> web.Response:
    return _state(request)


async def player_action(request: web.Request) -> web.Response:
    action = request.match_info["action"]
    if action not in PLAYER_ACTIONS:
        raise CoreError(f"Unbekannte Aktion: {action}", "not_found", 404)
    await _core(request).player_action(action)
    return _state(request)


async def player_seek(request: web.Request) -> web.Response:
    body = await _body(request)
    await _core(request).seek(max(0.0, _num(body, "position")))
    return _state(request)


async def player_volume(request: web.Request) -> web.Response:
    body = await _body(request)
    await _core(request).set_volume(_num(body, "volume"))
    return _state(request)


async def player_mode(request: web.Request) -> web.Response:
    body = await _body(request)
    repeat = body.get("repeat")
    if repeat is not None and not isinstance(repeat, str):
        raise CoreError("repeat muss off, one oder all sein", "bad_request")
    await _core(request).set_mode(shuffle=_opt_bool(body, "shuffle"), repeat=repeat,
                                  dj_mode=_opt_bool(body, "dj_mode"))
    return _state(request)


async def play(request: web.Request) -> web.Response:
    body = await _body(request)
    ref = body.get("ref")
    query = body.get("query")
    when = body.get("when") or "now"
    if (ref is not None and not isinstance(ref, str)) or \
            (query is not None and not isinstance(query, str)) or not isinstance(when, str):
        raise CoreError("ref/query/when muessen Strings sein", "bad_request")
    item = await _core(request).play(ref=ref, query=query, when=when)
    return web.json_response({"item": item.to_json()})


# --------------------------------------------------------------------------- Suche & Queue
async def search(request: web.Request) -> web.Response:
    q = request.query.get("q", "").strip()
    source = request.query.get("source", "all") or "all"
    limit = _int_q(request, "limit", 20, 1, 100)
    if not q:
        return web.json_response({"results": {"jellyfin": [], "youtube": []}})
    failed: list[str] = []
    res = await _core(request).search(q, source, limit, failed=failed)
    return web.json_response({"results": {k: _tracks(v) for k, v in res.items()},
                              "failed_sources": sorted(failed)})


async def queue_edit(request: web.Request) -> web.Response:
    body = await _body(request)
    action = body.get("action")
    values = body.get("values", [])
    if (action not in ("replace", "next", "end", "play", "remove", "undo")
            or not isinstance(values, list) or len(values) > 5000
            or not all(isinstance(v, str) and v.strip() for v in values)
            or (action == "undo") != (not values)
            or (action == "play" and len(values) != 1)):
        raise CoreError("Ungültige Warteschlangenaktion oder Auswahl", "bad_request")
    await _core(request).edit_queue(action, values)
    return _queue(request)


async def queue_get(request: web.Request) -> web.Response:
    return _queue(request)


async def queue_clear(request: web.Request) -> web.Response:
    await _core(request).queue_clear()
    return _queue(request)


async def queue_remove(request: web.Request) -> web.Response:
    await _core(request).queue_remove(request.match_info["id"])
    return _queue(request)


async def queue_move(request: web.Request) -> web.Response:
    body = await _body(request)
    await _core(request).queue_move(request.match_info["id"], int(_num(body, "index")))
    return _queue(request)


# --------------------------------------------------------------------------- Bibliothek
def _browse(rows: list[dict], kind: str) -> list[dict]:
    out = []
    for r in rows:
        row = dict(r)
        row.setdefault("ref", f"jellyfin:{row.get('id')}")
        row["type"] = kind
        out.append(row)
    return out


def _typed_tracks(tracks: list[Track]) -> list[dict]:
    out = []
    for t in tracks:
        d = t.to_json()
        d["type"] = "track"
        out.append(d)
    return out


async def library_list(request: web.Request) -> web.Response:
    kind = request.match_info["kind"]
    lib = _jellyfin(request)
    limit = _int_q(request, "limit", 100, 1, 1000)
    offset = _int_q(request, "offset", 0, 0, 10 ** 7)
    if kind == "artists":
        items = _browse(await _jf_call(lib.artists(limit, offset)), "artist")
    elif kind == "albums":
        artist = request.query.get("artist_id") or None
        items = _browse(await _jf_call(lib.albums(limit, offset, artist_id=artist)), "album")
    elif kind == "playlists":
        items = _browse(await _jf_call(lib.playlists(limit, offset)), "playlist")
    elif kind == "recent":
        items = _typed_tracks(await _jf_call(lib.recent(limit, offset)))
    elif kind == "recommended":
        core = _core(request)
        assert core.radio is not None and core.controller is not None
        pool = await _jf_call(lib.random(min(limit * 4, 100), offset))
        cur = core.controller.current
        ranked = await core.radio.recommend(pool, cur.track if cur else None, limit)
        items = _typed_tracks(ranked)
    elif kind == "random":
        items = _typed_tracks(await _jf_call(lib.random(limit, offset)))
    else:
        raise CoreError(f"Unbekannte Liste: {kind}", "not_found", 404)
    return web.json_response({"items": items})


async def _collection_tracks(request: web.Request, fetch, key: str) -> list[Track]:
    tracks: list[Track] = []
    while True:
        batch = await _jf_call(fetch(key, limit=200, offset=len(tracks)))
        if len(tracks) + len(batch) > 5000:
            raise CoreError("Sammlung enthält mehr als 5000 Titel.", "collection_too_large", 413)
        tracks.extend(batch)
        if len(batch) < 200:
            break
    await _core(request).remember_collection(tracks)
    return tracks


async def library_album(request: web.Request) -> web.Response:
    lib = _jellyfin(request)
    aid = request.match_info["id"]
    info = await _jf_call(lib.album(aid))
    if info is None:
        raise CoreError("Album nicht gefunden", "not_found", 404)
    tracks = await _collection_tracks(request, lib.album_tracks, aid)
    return web.json_response({"album": _browse([info], "album")[0], "tracks": _tracks(tracks)})


async def library_playlist(request: web.Request) -> web.Response:
    lib = _jellyfin(request)
    pid = request.match_info["id"]
    info = await _jf_call(lib.playlist(pid))
    if info is None:
        raise CoreError("Playlist nicht gefunden", "not_found", 404)
    tracks = await _collection_tracks(request, lib.playlist_tracks, pid)
    return web.json_response({"playlist": _browse([info], "playlist")[0],
                              "tracks": _tracks(tracks)})


# --------------------------------------------------------------------------- Lokale Playlists
def _playlists(request: web.Request):
    pl = _core(request).playlists
    assert pl is not None
    return pl


def _playlist_or_404(request: web.Request, name: str):
    found = _playlists(request).get_by_name(name)
    if found is None:
        raise CoreError(f"Playlist '{name}' gibt es nicht", "not_found", 404)
    return found


async def playlists_list(request: web.Request) -> web.Response:
    infos = await asyncio.to_thread(_playlists(request).list)
    return web.json_response({"items": [
        {"name": i.name, "count": i.track_count, "id": i.id, "updated_at": i.updated_at}
        for i in infos]})


async def playlists_create(request: web.Request) -> web.Response:
    body = await _body(request)
    name = body.get("name")
    if not isinstance(name, str) or not name.strip():
        raise CoreError("name fehlt", "bad_request")
    try:
        info = await asyncio.to_thread(_playlists(request).create, name)
    except DuplicateName:
        raise CoreError(f"Playlist '{name.strip()}' gibt es schon", "conflict", 409) from None
    return web.json_response({"name": info.name, "count": 0, "tracks": [], "id": info.id},
                             status=201)


async def playlist_get(request: web.Request) -> web.Response:
    pl = await asyncio.to_thread(_playlist_or_404, request, request.match_info["name"])
    return web.json_response({"name": pl.name, "count": len(pl.tracks), "id": pl.id,
                              "tracks": _tracks(pl.tracks)})


async def playlist_delete(request: web.Request) -> web.Response:
    pl = await asyncio.to_thread(_playlist_or_404, request, request.match_info["name"])
    await asyncio.to_thread(_playlists(request).delete, pl.id)
    return web.json_response({"ok": True})


async def playlist_add(request: web.Request) -> web.Response:
    body = await _body(request)
    ref = body.get("ref")
    if not isinstance(ref, str) or not ref:
        raise CoreError("ref fehlt", "bad_request")
    pl = await asyncio.to_thread(_playlist_or_404, request, request.match_info["name"])
    track = await _core(request).lookup_ref(ref)
    await asyncio.to_thread(_playlists(request).add, pl.id, str(track.ref), track)
    pl = await asyncio.to_thread(_playlist_or_404, request, pl.name)
    return web.json_response({"name": pl.name, "count": len(pl.tracks), "id": pl.id,
                              "tracks": _tracks(pl.tracks)})


async def playlist_remove(request: web.Request) -> web.Response:
    pl = await asyncio.to_thread(_playlist_or_404, request, request.match_info["name"])
    n = await asyncio.to_thread(_playlists(request).remove_ref, pl.id, request.match_info["ref"])
    if not n:
        raise CoreError("Titel ist nicht in der Playlist", "not_found", 404)
    pl = await asyncio.to_thread(_playlist_or_404, request, pl.name)
    return web.json_response({"name": pl.name, "count": len(pl.tracks), "id": pl.id,
                              "tracks": _tracks(pl.tracks)})


# --------------------------------------------------------------------------- Cache
def _cache_listing(core: Core) -> dict[str, Any]:
    assert core.cache is not None and core.db is not None
    entries = []
    for e in core.cache.entries():
        row: dict[str, Any] = {"ref": e.ref, "title": e.title, "artist": e.artist,
                               "bytes": e.size, "pinned": e.pinned, "last_used": e.last_used,
                               "added_at": e.added_at, "source": e.source}
        track = core.db.get_track(e.ref)
        if track is not None:
            row["track"] = track.to_json()
        entries.append(row)
    return {"entries": entries, "total_bytes": core.cache.total_bytes(),
            "limit_bytes": core.cache.settings.max_bytes}


async def cache_get(request: web.Request) -> web.Response:
    return web.json_response(await asyncio.to_thread(_cache_listing, _core(request)))


async def cache_pin(request: web.Request) -> web.Response:
    core = _core(request)
    body = await _body(request)
    pinned = _opt_bool(body, "pinned")
    if pinned is None:
        raise CoreError("pinned (true/false) fehlt", "bad_request")
    assert core.cache is not None
    if not await asyncio.to_thread(core.cache.set_pinned, request.match_info["ref"], pinned):
        raise CoreError("Nicht im Cache", "not_found", 404)
    return web.json_response(await asyncio.to_thread(_cache_listing, core))


async def cache_delete(request: web.Request) -> web.Response:
    core = _core(request)
    assert core.cache is not None
    if not await asyncio.to_thread(core.cache.delete, request.match_info["ref"], force=True):
        raise CoreError("Nicht im Cache", "not_found", 404)
    await core.refresh_cache_bytes()
    return web.json_response(await asyncio.to_thread(_cache_listing, core))


# --------------------------------------------------------------------------- Verlauf & Statistik
def _history_rows(core: Core, limit: int, offset: int) -> list[dict]:
    from djqwen.library.adapters import _record_to_track
    assert core.history is not None and core.db is not None
    out = []
    for rec in core.history.recent(limit, offset=offset):
        track = _record_to_track(rec, core.db)
        out.append({"track": track.to_json(), "played_at": rec.played_at,
                    "seconds": rec.seconds, "skipped": rec.skipped})
    return out


async def history(request: web.Request) -> web.Response:
    limit = _int_q(request, "limit", 50, 1, 1000)
    offset = _int_q(request, "offset", 0, 0, 10 ** 7)
    rows = await asyncio.to_thread(_history_rows, _core(request), limit, offset)
    return web.json_response({"items": rows})


def _stats(core: Core) -> dict[str, Any]:
    assert core.stats is not None and core.cache is not None
    s = core.stats.summary()
    return {
        "total_plays": s.total_plays,
        "total_skips": s.total_skips,
        "unique_tracks": s.unique_tracks,
        "listened_seconds": round(s.total_seconds, 1),
        "cache_bytes": core.cache.total_bytes(),
        "first_play": s.first_play,
        "last_play": s.last_play,
        "top_artists": [{"name": r.key, "count": r.plays}
                        for r in core.stats.top_artists(10) if r.key],
        "top_tracks": [{"title": r.title, "artist": r.artist, "ref": r.key, "count": r.plays}
                       for r in core.stats.top_tracks(10)],
        "most_skipped": [{"title": r.title, "artist": r.artist, "ref": r.key, "count": r.skips}
                         for r in core.stats.skip_rates(10) if r.skips],
    }


async def stats(request: web.Request) -> web.Response:
    return web.json_response(await asyncio.to_thread(_stats, _core(request)))


# --------------------------------------------------------------------------- DJ & Settings
async def clear_chat(request: web.Request) -> web.Response:
    assistant = _core(request).assistant
    assert assistant is not None
    await assistant.clear_context()
    return web.json_response({"ok": True})


async def dj_ask(request: web.Request) -> web.Response:
    body = await _body(request)
    text = body.get("text")
    if not isinstance(text, str) or not text.strip():
        raise CoreError("text fehlt", "bad_request")
    return web.json_response(await _core(request).ask(text))


async def settings_get(request: web.Request) -> web.Response:
    return web.json_response(_core(request).settings_dict())


async def settings_patch(request: web.Request) -> web.Response:
    body = await _body(request)
    return web.json_response(await _core(request).patch_settings(body))


# --------------------------------------------------------------------------- Artwork
async def artwork(request: web.Request) -> web.Response:
    ref = request.match_info["ref"]
    if ":" not in ref:
        raise CoreError(f"Ungueltige Referenz: {ref}", "bad_ref")
    size = _int_q(request, "size", 0, 0, 2048)
    try:
        data = await request.app[ARTWORK_KEY].get(ref, size)
    except ValueError:
        raise CoreError(f"Ungueltige Referenz: {ref}", "bad_ref") from None
    if not data:
        raise CoreError("Kein Cover vorhanden", "no_artwork", 404)
    return web.Response(body=data, content_type="image/jpeg",
                        headers={"Cache-Control": "private, max-age=86400"})


# --------------------------------------------------------------------------- Routen
def setup(app: web.Application) -> None:
    r = app.router
    r.add_get(f"{API}/state", get_state)
    r.add_post(f"{API}/player/seek", player_seek)
    r.add_post(f"{API}/player/volume", player_volume)
    r.add_post(f"{API}/player/mode", player_mode)
    r.add_post(f"{API}/player/{{action}}", player_action)
    r.add_post(f"{API}/play", play)
    r.add_get(f"{API}/search", search)
    r.add_get(f"{API}/queue", queue_get)
    r.add_post(f"{API}/queue/edit", queue_edit)
    r.add_delete(f"{API}/queue", queue_clear)
    r.add_delete(f"{API}/queue/{{id}}", queue_remove)
    r.add_post(f"{API}/queue/{{id}}/move", queue_move)
    r.add_get(f"{API}/library/albums/{{id}}", library_album)
    r.add_get(f"{API}/library/playlists/{{id}}", library_playlist)
    r.add_get(f"{API}/library/{{kind}}", library_list)
    r.add_get(f"{API}/playlists", playlists_list)
    r.add_post(f"{API}/playlists", playlists_create)
    r.add_get(f"{API}/playlists/{{name}}", playlist_get)
    r.add_delete(f"{API}/playlists/{{name}}", playlist_delete)
    r.add_post(f"{API}/playlists/{{name}}/tracks", playlist_add)
    r.add_delete(f"{API}/playlists/{{name}}/tracks/{{ref}}", playlist_remove)
    r.add_get(f"{API}/cache", cache_get)
    r.add_post(f"{API}/cache/{{ref}}/pin", cache_pin)
    r.add_delete(f"{API}/cache/{{ref}}", cache_delete)
    r.add_get(f"{API}/history", history)
    r.add_get(f"{API}/stats", stats)
    r.add_post(f"{API}/dj/ask", dj_ask)
    r.add_delete(f"{API}/dj/ask", clear_chat)
    r.add_get(f"{API}/settings", settings_get)
    r.add_patch(f"{API}/settings", settings_patch)
    r.add_get(f"{API}/artwork/{{ref}}", artwork)
