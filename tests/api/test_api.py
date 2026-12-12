"""API v1 gegen einen echten Core (NullOutput, Fake-Jellyfin/LLM, gemocktes yt-dlp)."""

from __future__ import annotations

import json
from urllib.parse import quote

from djqwen.api.testing import TOKEN


def seg(ref: str) -> str:
    """Wie die App (APIClient.segment): ':' bleibt, '/', '?', '#', '%' kodiert."""
    return quote(ref, safe=":")


def file_ref(h, name: str) -> str:
    return f"file:{h.local[name]}"


# --------------------------------------------------------------------------- Sicherheit
async def test_healthz_ohne_auth_rest_mit(harness):
    c = harness.client
    r = await c.get("/healthz")
    assert r.status == 200 and (await r.json())["ok"] is True
    r = await c.get("/api/v1/state")
    assert r.status == 401
    body = await r.json()
    assert body["code"] == "unauthorized" and body["error"]
    r = await c.get("/api/v1/state", headers={"Authorization": "Bearer falsch"})
    assert r.status == 401
    r = await c.get("/api/v1/state", headers=harness.auth)
    assert r.status == 200
    # Token in der Query gilt nur fuer den WebSocket
    r = await c.get(f"/api/v1/state?token={TOKEN}")
    assert r.status == 401
    # keine CORS-Header
    assert "Access-Control-Allow-Origin" not in r.headers


async def test_browser_origin_und_fremder_host_abgelehnt(harness):
    r = await harness.req("GET", "/state", headers={"Origin": "http://127.0.0.1:8765"})
    assert r.status == 403 and (await r.json())["code"] == "origin_forbidden"
    r = await harness.req("GET", "/state", headers={"Host": "evil.example:8765"})
    assert r.status == 403 and (await r.json())["code"] == "host_forbidden"


async def test_zahlen_muessen_endlich_sein(harness):
    for raw in ('{"volume": NaN}', '{"volume": Infinity}', '{"position": -Infinity}'):
        path = "/player/seek" if "position" in raw else "/player/volume"
        r = await harness.req("POST", path, data=raw,
                              headers={"Content-Type": "application/json"})
        body = await r.json()
        assert r.status == 400 and body["code"] == "bad_request" and body["error"], raw


async def test_unbekannte_route_liefert_fehlerobjekt(harness):
    r = await harness.req("GET", "/gibtsnicht")
    body = await r.json()
    assert r.status == 404 and set(body) >= {"error", "code"}


async def test_websocket_auth_und_erstes_state(harness):
    c = harness.client
    r = await c.get("/api/v1/events")
    assert r.status == 401
    ws = await c.ws_connect(f"/api/v1/events?token={TOKEN}")
    msg = await ws.receive(timeout=5)
    first = json.loads(msg.data)
    assert first["type"] == "state"
    assert set(first["data"]["health"]) == {"audio", "jellyfin", "llm", "tts", "youtube"}
    assert "bpm" in first["data"] and "cache_bytes" in first["data"]
    await ws.close()
    ws = await c.ws_connect("/api/v1/events", headers=harness.auth)
    assert json.loads((await ws.receive(timeout=5)).data)["type"] == "state"
    await ws.close()


async def test_fehlerformat(harness):
    r = await harness.req("POST", "/player/seek", data="kein json",
                          headers={"Content-Type": "application/json"})
    body = await r.json()
    assert r.status == 400 and body == {"error": "Ungueltiges JSON", "code": "bad_json"}
    body = await harness.json("GET", "/gibtsnicht", status=404)
    assert body["code"] == "not_found"
    body = await harness.json("POST", "/player/tanzen", status=404)
    assert set(body) == {"error", "code"}
    body = await harness.json("POST", "/play", json={"when": "now"}, status=400)
    assert body["code"] == "bad_request"
    body = await harness.json("POST", "/play", json={"ref": "kaputt"}, status=400)
    assert body["code"] == "bad_ref"


# --------------------------------------------------------------------------- Suche & Play
async def test_suche_alle_quellen(harness):
    body = await harness.json("GET", "/search?q=nightcall")
    res = body["results"]
    assert [t["title"] for t in res["jellyfin"]] == ["Nightcall"]
    assert res["jellyfin"][0]["ref"] == "jellyfin:t1"
    assert res["youtube"] and res["youtube"][0]["source"] == "youtube"
    body = await harness.json("GET", "/search?q=alpha&source=file")
    assert body["results"]["file"][0]["title"] == "Alpha"
    assert body["results"]["jellyfin"] == [] and body["results"]["youtube"] == []
    body = await harness.json("GET", "/search?q=")
    assert body == {"results": {"jellyfin": [], "youtube": []}}


async def test_suche_ohne_netz_ist_leer_nicht_500(harness):
    harness.yt.fail = True
    body = await harness.json("GET", "/search?q=irgendwas&source=youtube")
    assert body["results"]["youtube"] == []
    body = await harness.json("GET", "/search?q=irgendwas")
    assert body["results"]["youtube"] == []


async def test_play_player_befehle(harness):
    ref = file_ref(harness, "Alpha")
    body = await harness.json("POST", "/play", json={"ref": ref, "when": "now"})
    assert body["item"]["track"]["ref"] == ref
    await harness.wait_for(lambda: harness.core.snapshot()["state"] == "playing")
    st = await harness.json("POST", "/player/pause")
    assert st["state"] == "paused"
    st = await harness.json("POST", "/player/toggle")
    assert st["state"] == "playing"
    st = await harness.json("POST", "/player/volume", json={"volume": 250})
    assert st["volume"] == 250
    st = await harness.json("POST", "/player/mode",
                            json={"shuffle": True, "repeat": "all", "dj_mode": False})
    assert st["shuffle"] is True and st["repeat"] == "all"
    body = await harness.json("POST", "/player/mode", json={"repeat": "nie"}, status=400)
    assert body["code"] == "bad_request"
    st = await harness.json("POST", "/player/seek", json={"position": 1.0})
    assert st["track"]["title"] == "Alpha"
    st = await harness.json("POST", "/player/stop")
    assert st["state"] == "stopped"


async def test_play_per_query_und_jellyfin_stream(harness):
    body = await harness.json("POST", "/play", json={"query": "Midnight City", "when": "now"})
    assert body["item"]["track"]["ref"] == "jellyfin:t2"
    await harness.wait_for(lambda: harness.core.snapshot()["state"] == "playing")
    # Jellyfin-Play-Reporting: Start gemeldet
    await harness.wait_for(lambda: "/Sessions/Playing" in harness.jf.session_paths())
    await harness.json("POST", "/player/stop")
    await harness.wait_for(lambda: "/Sessions/Playing/Stopped" in harness.jf.session_paths())
    # Der Jellyfin-Schluessel verlaesst den Kern nie (Review-Fund 3)
    from djqwen.api.testing import JF_KEY
    assert harness.jf.stream_queries and all("ApiKey" not in q for q in harness.jf.stream_queries)
    for path in ("/state", "/queue", "/history", "/search?q=Midnight&source=jellyfin",
                 "/library/albums", "/library/recent"):
        text = await (await harness.req("GET", path)).text()
        assert JF_KEY not in text, path
    assert body["item"]["track"]["artwork_url"].startswith("/api/v1/artwork/jellyfin:")
    rows = harness.core.db.query("SELECT payload, artwork_url FROM tracks")
    assert rows and all(JF_KEY not in (r["payload"] + r["artwork_url"]) for r in rows)


# --------------------------------------------------------------------------- Queue
async def test_queue_verwalten(harness):
    await harness.json("POST", "/play", json={"ref": file_ref(harness, "Alpha"), "when": "now"})
    b = (await harness.json("POST", "/play",
                            json={"ref": file_ref(harness, "Beta"), "when": "end"}))["item"]
    g = (await harness.json("POST", "/play",
                            json={"ref": file_ref(harness, "Gamma"), "when": "end"}))["item"]
    q = await harness.json("GET", "/queue")
    assert [i["id"] for i in q["items"]] == [b["id"], g["id"]]       # nur kommende
    q = await harness.json("POST", f"/queue/{g['id']}/move", json={"index": 0})
    assert [i["id"] for i in q["items"]] == [g["id"], b["id"]]
    q = await harness.json("DELETE", f"/queue/{b['id']}")
    assert [i["id"] for i in q["items"]] == [g["id"]]
    body = await harness.json("DELETE", "/queue/gibtsnicht", status=404)
    assert body["code"] == "not_found"
    q = await harness.json("DELETE", "/queue")
    assert q["items"] == []


# --------------------------------------------------------------------------- Bibliothek
async def test_bibliothek(harness):
    body = await harness.json("GET", "/library/artists?limit=10")
    assert body["items"][0]["name"] == "Kavinsky"
    body = await harness.json("GET", "/library/albums?artist_id=ar1")
    album = body["items"][0]
    assert album["id"] == "a1" and album["ref"] == "jellyfin:a1" and album["type"] == "album"
    body = await harness.json("GET", "/library/albums/a1")
    assert body["album"]["name"] == "OutRun" and len(body["tracks"]) == 3
    body = await harness.json("GET", "/library/playlists")
    assert body["items"][0]["name"] == "Synthwave"
    body = await harness.json("GET", "/library/playlists/p1")
    assert body["playlist"]["id"] == "p1" and len(body["tracks"]) == 2
    body = await harness.json("GET", "/library/recent")
    assert body["items"][0]["type"] == "track" and ":" in body["items"][0]["ref"]
    await harness.json("GET", "/library/random")
    await harness.json("GET", "/library/albums/gibtsnicht", status=404)
    await harness.json("GET", "/library/quatsch", status=404)


async def test_bibliothek_ohne_jellyfin(make_harness):
    h = await make_harness(jellyfin=False, llm=False)
    body = await h.json("GET", "/library/artists", status=503)
    assert body["code"] == "jellyfin_disabled"
    st = await h.json("GET", "/state")
    assert st["health"]["jellyfin"]["ok"] is None
    assert st["health"]["llm"]["ok"] is None


# --------------------------------------------------------------------------- Playlists
async def test_lokale_playlists(harness):
    await harness.json("POST", "/playlists", json={"name": "Abend"}, status=201)
    body = await harness.json("POST", "/playlists", json={"name": "Abend"}, status=409)
    assert body["code"] == "conflict"
    ref = file_ref(harness, "Beta")
    body = await harness.json("POST", f"/playlists/{seg('Abend')}/tracks", json={"ref": ref})
    assert [t["ref"] for t in body["tracks"]] == [ref]
    await harness.json("POST", f"/playlists/{seg('Abend')}/tracks",
                       json={"ref": "jellyfin:t1"})
    body = await harness.json("GET", "/playlists")
    assert body["items"][0]["name"] == "Abend" and body["items"][0]["count"] == 2
    body = await harness.json("GET", f"/playlists/{seg('Abend')}")
    assert [t["title"] for t in body["tracks"]] == ["Beta", "Nightcall"]
    body = await harness.json("DELETE", f"/playlists/{seg('Abend')}/tracks/{seg(ref)}")
    assert [t["ref"] for t in body["tracks"]] == ["jellyfin:t1"]
    await harness.json("DELETE", f"/playlists/{seg('Abend')}/tracks/{seg(ref)}", status=404)
    await harness.json("DELETE", f"/playlists/{seg('Abend')}")
    await harness.json("GET", f"/playlists/{seg('Abend')}", status=404)


# --------------------------------------------------------------------------- Cache & Downloads
async def test_youtube_download_cache_pin_delete(harness):
    ref = "youtube:yt000000002"
    await harness.json("GET", "/search?q=sunset&source=youtube")
    await harness.json("POST", "/play", json={"ref": ref, "when": "now"})
    await harness.wait_for(lambda: any(e.type == "download" and e.data["state"] == "done"
                                       for e in harness.events))
    states = [e.data["state"] for e in harness.events if e.type == "download"]
    assert states[0] == "running" and states[-1] == "done"
    await harness.wait_for(lambda: harness.core.snapshot()["state"] == "playing")
    body = await harness.json("GET", "/cache")
    entry = body["entries"][0]
    assert entry["ref"] == ref and entry["bytes"] > 0 and entry["pinned"] is False
    assert entry["track"]["title"] == "Sunset"
    assert body["total_bytes"] == entry["bytes"] and body["limit_bytes"] > 0
    body = await harness.json("POST", f"/cache/{seg(ref)}/pin", json={"pinned": True})
    assert body["entries"][0]["pinned"] is True
    await harness.json("POST", "/player/stop")
    body = await harness.json("DELETE", f"/cache/{seg(ref)}")
    assert body["entries"] == []
    await harness.json("DELETE", f"/cache/{seg(ref)}", status=404)


# --------------------------------------------------------------------------- Verlauf/Statistik
async def test_verlauf_und_statistik(harness):
    await harness.json("POST", "/play", json={"ref": file_ref(harness, "Alpha"), "when": "now"})
    await harness.wait_for(lambda: harness.core.snapshot()["state"] == "playing")
    await harness.json("POST", "/player/next")          # leer -> stop = Skip
    await harness.wait_for(lambda: harness.core.snapshot()["state"] == "stopped")
    body = await harness.json("GET", "/history?limit=10")
    entry = body["items"][0]
    assert entry["track"]["title"] == "Alpha" and entry["skipped"] is True
    assert entry["played_at"] > 0
    stats = await harness.json("GET", "/stats")
    assert stats["total_plays"] == 1 and stats["total_skips"] == 1
    assert stats["top_artists"][0] == {"name": "Testband", "count": 1}


# --------------------------------------------------------------------------- Settings
async def test_settings(harness):
    s = await harness.json("GET", "/settings")
    assert set(s) == {"moderation_enabled", "moderation_style", "moderation_every", "crossfade_seconds",
                      "cache_limit_bytes"}
    assert "token" not in json.dumps(s) and "key" not in json.dumps(s)
    s = await harness.json("PATCH", "/settings",
                           json={"crossfade_seconds": 3.5, "moderation_enabled": False})
    assert s["crossfade_seconds"] == 3.5 and s["moderation_enabled"] is False
    assert harness.core.engine.settings.crossfade == 3.5
    assert harness.core.controller.narrator is None
    assert harness.core.db.get_setting("crossfade_seconds") == 3.5
    body = await harness.json("PATCH", "/settings", json={"jellyfin_api_key": "x"}, status=400)
    assert body["code"] == "unknown_setting"
    body = await harness.json("PATCH", "/settings", json={"moderation_every": 0}, status=400)
    assert body["code"] == "bad_value"


# --------------------------------------------------------------------------- Artwork
async def test_artwork_proxy_und_cache(harness):
    r = await harness.req("GET", "/artwork/jellyfin:a1?size=32")
    assert r.status == 200 and r.content_type == "image/jpeg"
    data = await r.read()
    assert data[:2] == b"\xff\xd8"
    # Titel ohne eigenes Bild -> Album-Cover; Bild liegt danach auf Platte
    r = await harness.req("GET", "/artwork/jellyfin:t1")
    assert r.status == 200
    import os
    files = [f for _d, _s, fs in os.walk(harness.config.artwork_dir) for f in fs]
    assert len(files) == 2
    r = await harness.req("GET", f"/artwork/{seg(file_ref(harness, 'Alpha'))}")
    assert r.status == 404 and (await r.json())["code"] == "no_artwork"
    r = await harness.req("GET", "/artwork/kaputt")
    assert r.status == 400


# --------------------------------------------------------------------------- DJ
async def test_dj_ask_ohne_llm_regeln(make_harness):
    h = await make_harness(llm=False, jellyfin=False)
    await h.json("POST", "/play", json={"ref": file_ref(h, "Alpha"), "when": "now"})
    await h.wait_for(lambda: h.core.snapshot()["state"] == "playing")
    body = await h.json("POST", "/dj/ask", json={"text": "pause"})
    assert isinstance(body["reply"], str) and isinstance(body["actions"], list)
    await h.json("POST", "/dj/ask", json={"text": ""}, status=400)


# --------------------------------------------------------------------------- Persistenz
async def test_queue_wird_wiederhergestellt(tmp_path, monkeypatch):
    from djqwen.api.testing import Harness
    h = await Harness(tmp_path, monkeypatch, jellyfin=False, llm=False).start()
    try:
        await h.json("POST", "/play", json={"ref": file_ref(h, "Alpha"), "when": "now"})
        await h.json("POST", "/play", json={"ref": file_ref(h, "Beta"), "when": "end"})
        await h.wait_for(lambda: h.core.snapshot()["state"] == "playing")
        await h.json("POST", "/player/volume", json={"volume": 80})
    finally:
        await h.close()
    h2 = await Harness(tmp_path, monkeypatch, jellyfin=False, llm=False).start()
    try:
        st = await h2.json("GET", "/state")
        assert st["state"] == "stopped" and st["track"] is None
        assert [i["track"]["title"] for i in st["queue"]["items"]] == ["Alpha", "Beta"]
        assert st["volume"] == 80
        await h2.json("POST", "/player/play")
        await h2.wait_for(lambda: (h2.core.snapshot()["track"] or {}).get("title") == "Alpha")
    finally:
        await h2.close()


async def test_zahlen_nan_und_unendlich_sind_400(harness):
    """Fund 12: NaN/Infinity (Python-json akzeptiert sie) duerfen nicht durchrutschen."""
    hdr = {"Content-Type": "application/json"}
    for path, body in (("/player/volume", '{"volume": NaN}'),
                       ("/player/volume", '{"volume": Infinity}'),
                       ("/player/seek", '{"position": -Infinity}'),
                       ("/queue/x/move", '{"index": Infinity}')):
        resp = await harness.req("POST", path, data=body, headers=hdr)
        assert resp.status == 400, (path, body, resp.status)
        assert (await resp.json())["code"] == "bad_request"
    st = await harness.json("GET", "/state")
    assert st["volume"] == 100


async def test_artwork_und_play_ausserhalb_der_wurzeln_verboten(harness, tmp_path):
    """Fund 10: kein Lesen beliebiger Dateien ueber /artwork/file:... oder /play."""
    from djqwen.audio.testing import write_tone
    secret = write_tone(tmp_path / "geheim.wav", [(1.0, 440, 0.4)])
    r = await harness.req("GET", f"/artwork/{seg('file:' + str(secret))}")
    assert r.status == 404
    called = []
    import djqwen.api.artwork as aw
    orig = aw.embedded_cover
    aw.embedded_cover = lambda p: called.append(p) or orig(p)
    try:
        await harness.req("GET", f"/artwork/{seg('file:' + str(secret))}?size=7")
    finally:
        aw.embedded_cover = orig
    assert called == []
    resp = await harness.req("POST", "/play", json={"ref": f"file:{secret}", "when": "now"})
    assert resp.status in (400, 404)
    assert harness.core.snapshot()["state"] != "playing"


async def test_narrations_kontext_aus_beat_uhrzeit_verlauf(harness):
    """Fund 8: der Core fuellt den Narrator-Kontext (Stimmung, Uhrzeit, Tage seit zuletzt)."""
    import time as _time

    from djqwen.model import Track, TrackRef
    core = harness.core
    assert core.controller.context_provider is not None
    nxt = Track(ref=TrackRef.parse("youtube:abc11111111"), title="N")
    core.history.log(nxt, seconds=100.0)
    core.db.execute("UPDATE plays SET played_at = ? WHERE ref = ?",
                    (_time.time() - 20 * 86400, "youtube:abc11111111"))
    core.beat.song_summary = lambda: {"seconds": 60.0, "bpm": 124.0, "energy": 0.6,
                                      "drops": 1, "section": "groove"}
    ctx = await core.controller.context_provider(Track(ref=TrackRef.parse("youtube:p"),
                                                       title="P"), nxt)
    assert ctx["hour"] == _time.localtime().tm_hour
    assert ctx["mood"]["bpm"] == 124.0
    assert 19.5 < ctx["next_days_since"] < 20.5
    ctx = await core.controller.context_provider(None, Track(ref=TrackRef.parse("youtube:q"),
                                                             title="Q"))
    assert "mood" not in ctx and "next_days_since" not in ctx


async def test_core_stop_bricht_downloads_ab(make_harness):
    """Fund 9: Core.stop bricht laufende YouTube-Downloads ab."""
    h = await make_harness(llm=False, jellyfin=False)
    yt = h.core.youtube
    assert yt is not None and not yt._shutdown.is_set()
    await h.core.stop()
    assert yt._shutdown.is_set()


async def test_moderationsstil_und_youtube(harness, monkeypatch):
    from djqwen.app import youtube_health
    from djqwen.config import Config
    monkeypatch.setattr("djqwen.app.shutil.which", lambda name: None)
    assert youtube_health(Config(youtube_enabled=False))["ok"] is None
    status = youtube_health(Config())
    assert status["ok"] is False and "ffmpeg" in status["detail"] and "ffprobe" in status["detail"]
    await harness.json("PATCH", "/settings", json={"moderation_style": "falsch"}, status=400)
    out = await harness.json("PATCH", "/settings", json={"moderation_style": "ruhig"})
    assert out["moderation_style"] == "ruhig"
