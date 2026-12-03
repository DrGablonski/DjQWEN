"""Ende-zu-Ende: Suche -> Play -> Crossfade -> Verlauf -> Events am WebSocket -> Auth ->
„Frag DjQwen“ mit LLM-Tool-Call -> DJ-Modus fuellt eine leere Queue."""

from __future__ import annotations

import asyncio
import json

from djqwen.api.testing import TOKEN


class WsRecorder:
    """Liest den WebSocket im Hintergrund mit (wie die App)."""

    def __init__(self, ws) -> None:
        self.ws = ws
        self.events: list[dict] = []
        self.task = asyncio.create_task(self._run())

    async def _run(self) -> None:
        async for msg in self.ws:
            self.events.append(json.loads(msg.data))

    def types(self) -> list[str]:
        return [e["type"] for e in self.events]

    async def wait(self, pred, timeout: float = 15.0):
        loop = asyncio.get_running_loop()
        end = loop.time() + timeout
        while loop.time() < end:
            res = pred(self.events)
            if res:
                return res
            await asyncio.sleep(0.05)
        raise AssertionError(f"Timeout; Events: {self.types()[-40:]}")

    async def close(self) -> None:
        await self.ws.close()
        self.task.cancel()


def tracks_seen(events: list[dict]) -> list[str]:
    return [e["data"]["track"]["title"] for e in events if e["type"] == "track"]


async def test_suche_play_crossfade_verlauf_events(make_harness):
    # 8-s-Titel: mit funktionierendem track_ending beginnt die Ueberblendung zu Beta frueh
    # (Restzeit <= crossfade); bei 4 s laege zwischen track(Alpha) und track(Beta) kein
    # position-Takt (1 s) mehr.
    h = await make_harness(seconds=8.0, speed=4.0)
    c = h.client
    # Auth: ohne Token kein WebSocket, keine API
    assert (await c.get("/api/v1/events")).status == 401
    assert (await c.get("/api/v1/events?token=falsch")).status == 401
    assert (await c.get("/api/v1/queue")).status == 401

    rec = WsRecorder(await c.ws_connect(f"/api/v1/events?token={TOKEN}"))
    try:
        await rec.wait(lambda ev: ev)
        assert rec.events[0]["type"] == "state"

        # Suche (lokale Dateien + Jellyfin + YouTube)
        res = (await h.json("GET", "/search?q=Testband&source=all"))["results"]
        titles = [t["title"] for t in res["file"]]
        assert {"Alpha", "Beta"} <= set(titles)
        alpha = next(t for t in res["file"] if t["title"] == "Alpha")
        beta = next(t for t in res["file"] if t["title"] == "Beta")

        # Play Alpha, Beta ans Ende -> automatischer Crossfade
        await h.json("POST", "/play", json={"ref": alpha["ref"], "when": "now"})
        await h.json("POST", "/play", json={"ref": beta["ref"], "when": "end"})
        await rec.wait(lambda ev: tracks_seen(ev) == ["Alpha", "Beta"])

        # Reihenfolge am WebSocket: state(playing) vor track(Alpha), position/beat dazwischen,
        # kein stopped zwischen den Titeln (= echte Ueberblendung)
        types = rec.types()
        i_alpha = next(i for i, e in enumerate(rec.events)
                       if e["type"] == "track" and e["data"]["track"]["title"] == "Alpha")
        i_beta = next(i for i, e in enumerate(rec.events)
                      if e["type"] == "track" and e["data"]["track"]["title"] == "Beta")
        assert any(e["type"] == "state" and e["data"]["state"] == "playing"
                   for e in rec.events[:i_alpha])
        between = rec.events[i_alpha:i_beta]
        assert {"position", "beat"} <= {e["type"] for e in between}
        assert not any(e["type"] == "state" and e["data"]["state"] == "stopped"
                       for e in between)
        beat = next(e for e in between if e["type"] == "beat")["data"]
        assert set(beat) == {"bpm", "phase", "energy", "drop"}
        assert all(t in ("state", "queue", "track", "position", "beat", "health", "dj",
                         "download", "error", "dj_message") for t in types)

        # Verlauf: Alpha ist (ganz, ohne Skip) gespielt
        hist = await h.json("GET", "/history")
        assert hist["items"][0]["track"]["title"] == "Alpha"
        assert hist["items"][0]["skipped"] is False
        assert hist["items"][0]["seconds"] > 1.0

        # Ende der Queue -> stopped, Beta landet ebenfalls im Verlauf
        await rec.wait(lambda ev: ev[-1]["type"] in ("state", "queue") and any(
            e["type"] == "state" and e["data"]["state"] == "stopped"
            for e in ev[i_beta:]))
        hist = await h.json("GET", "/history")
        assert [i["track"]["title"] for i in hist["items"][:2]] == ["Beta", "Alpha"]
    finally:
        await rec.close()


async def test_dj_ask_tool_call_reiht_titel_ein(harness):
    h = harness
    rec = WsRecorder(await h.client.ws_connect("/api/v1/events", headers=h.auth))
    try:
        body = await h.json("POST", "/dj/ask", json={"text": "spiel Tech Noir"})
        assert body["reply"] == "Alles klar, ist eingereiht!"
        assert body["actions"][0]["action"] == "play"
        assert body["actions"][0]["when"] == "end"
        # Nichts lief -> Titel startet sofort (Queue-Autoplay); sonst laege er in der Queue
        await rec.wait(lambda ev: "Tech Noir" in tracks_seen(ev))
        assert h.core.snapshot()["track"]["ref"] == "jellyfin:t3"
        await rec.wait(lambda ev: any(e["type"] == "dj_message" for e in ev))
        msg = next(e for e in rec.events if e["type"] == "dj_message")["data"]
        assert msg == {"role": "assistant", "text": "Alles klar, ist eingereiht!"}
        # waehrend etwas laeuft: zweiter Wunsch landet in der Queue
        await h.json("POST", "/dj/ask", json={"text": "spiel Nightcall"})
        q = await h.json("GET", "/queue")
        assert [i["track"]["title"] for i in q["items"]] == ["Nightcall"]
        # LLM bekam Tools angeboten
        assert any(call.get("tools") for call in h.llm.calls)
    finally:
        await rec.close()


async def test_dj_modus_fuellt_leere_queue(harness):
    h = harness
    st = await h.json("GET", "/state")
    assert st["queue"]["items"] == [] and st["state"] == "stopped"
    st = await h.json("POST", "/player/mode", json={"dj_mode": True})
    assert st["dj_mode"] is True
    await h.wait_for(lambda: h.core.snapshot()["state"] == "playing")
    snap = h.core.snapshot()
    assert snap["track"]["source"] == "jellyfin"
    assert all(i["origin"] == "dj" for i in snap["queue"]["items"])
    # Nachschub haelt die Queue gefuellt
    await h.wait_for(lambda: len(h.core.snapshot()["queue"]["items"]) >= 1)


async def test_health_meldet_fehlende_dienste_ohne_absturz(make_harness):
    h = await make_harness(jellyfin=False, llm=False, jellyfin_url="http://127.0.0.1:9",
                           jellyfin_api_key="x")
    # Jellyfin konfiguriert, aber nicht erreichbar: Kern startet trotzdem
    health = await h.core.check_health()
    assert health["jellyfin"]["ok"] is False and health["jellyfin"]["detail"]
    assert health["tts"]["ok"] is None
    st = await h.json("GET", "/state")
    assert st["health"]["jellyfin"]["ok"] is False
    body = await h.json("GET", "/search?q=alpha")
    assert body["results"]["jellyfin"] == []
