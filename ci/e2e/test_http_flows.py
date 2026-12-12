"""E2E: echte Nutzer-Abläufe über HTTP/WebSocket gegen den laufenden ``djqwen serve``-Prozess.

Läuft nur unter ``ci/e2e/stack.py`` (Fake-Jellyfin/LLM/yt-dlp, Datei-Quelle mit Testband-Tönen,
NullOutput in Echtzeit, Titel à 3 s).
"""

from __future__ import annotations

import asyncio
import os
from urllib.parse import quote

from conftest import BASE


def seg(s: str) -> str:
    """Pfadsegment wie die App (APIClient.segment) kodieren."""
    return quote(s, safe="")


async def file_track(api, title: str) -> dict:
    res = (await api.get("/search", params={"q": "Testband", "source": "all"}))["results"]
    return next(t for t in res["file"] if t["title"] == title)


# --------------------------------------------------------------------------- Grundlagen
async def test_healthz_und_zustand(api):
    async with api.s.get(BASE + "/healthz") as r:
        assert r.status == 200
        body = await r.json()
    assert body["ok"] is True and body["version"]

    st = await api.get("/state")
    assert st["state"] == "stopped"
    assert {"track", "queue", "health", "volume", "shuffle", "repeat", "dj_mode"} <= set(st)
    health = st["health"]
    assert "youtube" in health
    assert (await api.call("DELETE", "/dj/ask"))["ok"]
    assert health["jellyfin"]["ok"] is True          # Fake-Jellyfin per config.toml
    assert health["llm"]["ok"] is True               # Fake-LLM
    assert health["audio"]["ok"] is None             # --no-audio


async def test_fehlerformat_und_browser_sperre(api):
    body = await api.get("/gibtsnicht", status=404)
    assert set(body) == {"error", "code"}
    body = await api.post("/player/fliegen", status=404)
    assert body["code"] == "not_found"
    body = await api.post("/play", {"ref": 5}, status=400)
    assert body["code"] == "bad_request"
    body = await api.call("GET", "/state", status=403, headers={"Origin": "http://evil.example"})
    assert body["code"] == "origin_forbidden"


# --------------------------------------------------------------------------- Wiedergabe
async def test_suche_play_crossfade_verlauf(api, events):
    res = (await api.get("/search", params={"q": "Testband", "source": "all"}))["results"]
    assert {"Alpha", "Beta", "Gamma"} <= {t["title"] for t in res["file"]}
    alpha = next(t for t in res["file"] if t["title"] == "Alpha")
    beta = next(t for t in res["file"] if t["title"] == "Beta")
    assert alpha["ref"].startswith("file:") and alpha["artist"] == "Testband"

    await events.wait(lambda ev: ev and ev[0]["type"] == "state")
    item = (await api.post("/play", {"ref": alpha["ref"], "when": "now"}))["item"]
    assert item["track"]["ref"] == alpha["ref"]
    await api.post("/play", {"ref": beta["ref"], "when": "end"})

    await events.wait(lambda ev: events.tracks()[-2:] == ["Alpha", "Beta"])
    # Am Ende der Queue -> stopped
    await api.wait_state(lambda st: st["state"] == "stopped")
    types = {e["type"] for e in events.events}
    assert {"state", "track", "queue", "position"} <= types

    hist = (await api.get("/history", params={"limit": "5"}))["items"]
    assert [h["track"]["title"] for h in hist[:2]] == ["Beta", "Alpha"]
    assert hist[1]["skipped"] is False and hist[1]["seconds"] > 1.0
    stats = await api.get("/stats")
    assert stats["total_plays"] >= 2
    assert any(a["name"] == "Testband" for a in stats["top_artists"])


async def test_player_steuerung(api, events):
    alpha, beta = await file_track(api, "Alpha"), await file_track(api, "Beta")
    await api.post("/play", {"ref": alpha["ref"], "when": "now"})
    await api.post("/play", {"ref": beta["ref"], "when": "end"})
    await api.wait_state(lambda st: st["state"] == "playing")

    st = await api.post("/player/volume", {"volume": 42})
    assert st["volume"] == 42
    st = await api.post("/player/mode", {"shuffle": True, "repeat": "all"})
    assert st["shuffle"] is True and st["repeat"] == "all"
    st = await api.post("/player/mode", {"shuffle": False, "repeat": "off"})
    assert st["shuffle"] is False and st["repeat"] == "off"

    st = await api.post("/player/pause")
    assert st["state"] == "paused"
    # Seek laeuft asynchron ueber den Mixer: die Antwort kennt das Ziel noch nicht, das
    # position-Ereignis schon; nach dem Fortsetzen steht die Position dahinter.
    st = await api.post("/player/seek", {"position": 1.5})
    assert st["track"]["title"] == "Alpha"
    await events.wait(lambda ev: any(e["type"] == "position" and e["data"]["position"] == 1.5
                                     for e in ev))
    await api.post("/player/play")
    await api.wait_state(lambda st: st["state"] == "playing" and st["position"] >= 1.5)

    await api.post("/player/next")
    st = await api.wait_state(lambda st: (st.get("track") or {}).get("title") == "Beta")
    assert st["queue"]["items"] == []
    st = await api.post("/player/stop")
    assert st["state"] == "stopped"
    await api.post("/player/volume", {"volume": 100})

    body = await api.post("/player/seek", {}, status=400)
    assert body["code"] == "bad_request"


async def test_queue_verwalten(api):
    tracks = [await file_track(api, t) for t in ("Alpha", "Beta", "Gamma")]
    for t in tracks:
        await api.post("/play", {"ref": t["ref"], "when": "end"})
    await api.post("/player/pause")
    q = await api.get("/queue")
    titles = [i["track"]["title"] for i in q["items"]]
    # Der erste Titel startet automatisch (nichts lief) – der Rest liegt in der Queue
    assert titles == ["Beta", "Gamma"], titles

    gamma = q["items"][1]
    q = await api.post(f"/queue/{seg(gamma['id'])}/move", {"index": 0})
    assert [i["track"]["title"] for i in q["items"]] == ["Gamma", "Beta"]
    q = await api.call("DELETE", f"/queue/{seg(gamma['id'])}")
    assert [i["track"]["title"] for i in q["items"]] == ["Beta"]
    q = await api.call("DELETE", "/queue")
    assert q["items"] == []
    st = await api.post("/player/stop")
    assert st["state"] == "stopped"


# --------------------------------------------------------------------------- Bibliothek & Quellen
async def test_jellyfin_bibliothek_und_reporting(api, events):
    assert "items" in await api.get("/library/recommended", params={"limit": "3"})
    artists = (await api.get("/library/artists"))["items"]
    assert artists[0]["name"] == "Kavinsky"
    albums = (await api.get("/library/albums"))["items"]
    assert albums[0]["id"] == "a1"
    album = await api.get("/library/albums/a1")
    assert album["album"]["name"] == "OutRun" and len(album["tracks"]) >= 1
    pls = (await api.get("/library/playlists"))["items"]
    assert pls[0]["name"] == "Synthwave"
    detail = await api.get("/library/playlists/p1")
    assert [t["title"] for t in detail["tracks"]] == ["Nightcall", "Midnight City"]
    await api.get("/library/albums/gibtsnicht", status=404)

    async with api.s.get(BASE + "/api/v1/artwork/" + seg("jellyfin:a1"),
                         params={"size": "32"}) as r:
        assert r.status == 200
        assert r.content_type.startswith("image/")
        assert len(await r.read()) > 50

    await api.post("/play", {"ref": "jellyfin:t1", "when": "now"})
    await events.wait(lambda ev: "Nightcall" in events.tracks())
    await api.post("/player/stop")
    # Der Kern meldet die Wiedergabe an Jellyfin (Sessions/Playing …)
    jf = os.environ["DJQWEN_E2E_JELLYFIN_URL"]
    hdr = {"Authorization": f'MediaBrowser Token="{os.environ["DJQWEN_E2E_JELLYFIN_KEY"]}"'}

    async def reported() -> list[str]:
        async with api.s.get(jf + "/_e2e/requests", headers=hdr) as r:
            return [x["path"] for x in await r.json()]
    for _ in range(50):
        paths = await reported()
        if "/Sessions/Playing" in paths and "/Sessions/Playing/Stopped" in paths:
            break
        await asyncio.sleep(0.1)
    assert "/Sessions/Playing" in paths, paths


async def test_youtube_download_cache(api, events):
    await api.post("/play", {"ref": "youtube:yt000000002", "when": "now"})
    await events.wait(lambda ev: any(e["type"] == "download" and e["data"].get("state") == "done"
                                     for e in ev) or "Sunset" in events.tracks())
    await events.wait(lambda ev: "Sunset" in events.tracks())
    await api.post("/player/stop")

    cache = await api.get("/cache")
    entry = next(e for e in cache["entries"] if e["ref"] == "youtube:yt000000002")
    assert entry["bytes"] > 0 and entry["pinned"] is False
    assert cache["total_bytes"] >= entry["bytes"]
    ref = seg(entry["ref"])
    cache = await api.post(f"/cache/{ref}/pin", {"pinned": True})
    assert next(e for e in cache["entries"] if e["ref"] == entry["ref"])["pinned"] is True
    cache = await api.call("DELETE", f"/cache/{ref}")
    assert all(e["ref"] != entry["ref"] for e in cache["entries"])
    await api.call("DELETE", f"/cache/{ref}", status=404)


async def test_lokale_playlists(api):
    name = "Fahrt nach Köln / Nacht"
    await api.post("/playlists", {"name": name}, status=201)
    await api.post("/playlists", {"name": name}, status=409)
    alpha = await file_track(api, "Alpha")
    pl = await api.post(f"/playlists/{seg(name)}/tracks", {"ref": alpha["ref"]})
    pl = await api.post(f"/playlists/{seg(name)}/tracks", {"ref": "jellyfin:t2"})
    assert pl["count"] == 2
    lst = (await api.get("/playlists"))["items"]
    assert any(p["name"] == name and p["count"] == 2 for p in lst)
    pl = await api.get(f"/playlists/{seg(name)}")
    assert [t["title"] for t in pl["tracks"]] == ["Alpha", "Midnight City"]
    pl = await api.call("DELETE", f"/playlists/{seg(name)}/tracks/{seg(alpha['ref'])}")
    assert [t["title"] for t in pl["tracks"]] == ["Midnight City"]
    await api.call("DELETE", f"/playlists/{seg(name)}")
    await api.get(f"/playlists/{seg(name)}", status=404)


# --------------------------------------------------------------------------- DJ & Einstellungen
async def test_dj_ask_reiht_titel_ein(api, events):
    body = await api.post("/dj/ask", {"text": "spiel Tech Noir"})
    assert body["reply"] == "Alles klar, ist eingereiht!"
    assert body["actions"][0]["action"] == "play"
    await events.wait(lambda ev: "Tech Noir" in events.tracks())
    await events.wait(lambda ev: any(e["type"] == "dj_message" for e in ev))
    await api.post("/player/stop")
    await api.post("/dj/ask", {"text": "  "}, status=400)


async def test_einstellungen_patch_und_persistenz(api):
    before = await api.get("/settings")
    assert {"moderation_enabled", "moderation_every", "crossfade_seconds",
            "cache_limit_bytes"} <= set(before)
    after = await api.call("PATCH", "/settings", json={"moderation_every": 3,
                                                       "crossfade_seconds": 2.5})
    assert after["moderation_every"] == 3 and after["crossfade_seconds"] == 2.5
    assert (await api.get("/settings"))["moderation_every"] == 3
    body = await api.call("PATCH", "/settings", status=400, json={"gibtsnicht": 1})
    assert body["code"] == "unknown_setting"
    await api.call("PATCH", "/settings", json={k: before[k] for k in
                                               ("moderation_every", "crossfade_seconds")})


async def test_websocket_ohne_token_im_insecure_modus(api):
    async with api.s.ws_connect(BASE + "/api/v1/events") as ws:
        msg = await ws.receive_json(timeout=5)
    assert msg["type"] == "state" and "ts" in msg


async def test_queue_batch_und_undo(api):
    refs = [(await file_track(api, title))["ref"] for title in ("Alpha", "Beta", "Gamma")]
    path = "/queue/edit"
    await api.post(path, {"action": "replace", "values": [False]}, status=400)
    await api.post(path, {"action": "play", "values": ["unbekannt"]}, status=404)
    await api.post(path, {"action": "replace", "values": refs})
    await api.post("/player/pause")
    q = await api.get("/queue")
    ids = [it["id"] for it in q["items"]]
    assert len(ids) == 2
    await api.post(path, {"action": "remove", "values": ids + ["alt"]}, status=409)
    assert not (await api.post(path, {"action": "remove", "values": ids}))["items"]
    assert (await api.post(path, {"action": "undo"}))["items"] == q["items"]
    await api.post(path, {"action": "undo"}, status=409)
    q = await api.post(path, {"action": "play", "values": [ids[1]]})
    assert [it["id"] for it in q["items"]] == ids[:1]
    assert (await api.get("/state"))["track"]["title"] == "Gamma"
    q = await api.post(path, {"action": "next", "values": refs[:1]})
    assert [it["track"]["title"] for it in q["items"]] == ["Alpha", "Beta"]


async def test_chat_playlist_ohne_wiedergabe(api):
    reply = await api.post("/dj/ask", {"text": "Mach eine Playlist für Testband"})
    assert reply["actions"][0]["action"] == "create_playlist"
    playlist = await api.get("/playlists/" + seg(reply["actions"][0]["name"]))
    assert playlist["tracks"]
    assert (await api.get("/state"))["state"] == "stopped"
    await api.call("DELETE", "/dj/ask")


async def test_radio_mit_starttitel(api):
    track = await file_track(api, "Beta")
    await api.post("/play", {"ref": track["ref"], "when": "radio"})
    state = await api.wait_state(lambda st: st["state"] == "playing")
    assert state["dj_mode"] and state["track"]["title"] == "Beta"
    await api.post("/player/mode", {"dj_mode": False})
