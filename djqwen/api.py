"""Lokales HTTP-API (G5, M1): JSON-Endpunkte + WebSocket-Push + Mini-Dashboard.

Der Kern lauscht nur auf 127.0.0.1; CORS steht trotzdem offen, damit die
Tauri-Webview spaeter von eigener Origin fragen darf. Authentifizierung
(Schluesselbund-Token) kommt erst mit M5.
"""

from __future__ import annotations

import asyncio
import logging

from aiohttp import WSMsgType, web

from .core import Core
from .ytdl import MediaError

log = logging.getLogger(__name__)

STATUS_INTERVAL = 0.5  # WS-Status-Push alle 0,5 s
API_PATHS = {"/status", "/cmd", "/healthz", "/baer.jpg"}
APP_CORE: web.AppKey["Core"] = web.AppKey("core", Core)


@web.middleware
async def _cors(request: web.Request, handler) -> web.Response:
    """Access-Control-Allow-Origin auf den API-Pfaden (+ OPTIONS-Preflight)."""
    if request.method == "OPTIONS" and request.path in API_PATHS:
        resp = web.Response(status=204)
    else:
        resp = await handler(request)
    if request.path in API_PATHS or request.method == "OPTIONS":
        resp.headers.setdefault("Access-Control-Allow-Origin", "*")
        resp.headers.setdefault("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        resp.headers.setdefault("Access-Control-Allow-Headers", "Content-Type")
    return resp


# ------------------------------------------------------------------ Endpunkte
async def _index(request: web.Request) -> web.Response:
    return web.Response(text=INDEX_HTML, content_type="text/html")


async def _healthz(request: web.Request) -> web.Response:
    return web.json_response({"ok": True})


async def _status(request: web.Request) -> web.Response:
    return web.json_response(request.app[APP_CORE].status())


async def _baer_jpg(request: web.Request) -> web.Response:
    """Letztes Baer-Bild (JPEG) fuer die Now-Playing-Buehne der App."""
    jpeg = request.app[APP_CORE].baer_jpeg
    if not jpeg:
        return web.json_response({"ok": False}, status=404)
    return web.Response(body=jpeg, content_type="image/jpeg")


async def _cmd(request: web.Request) -> web.Response:
    core: Core = request.app[APP_CORE]
    player = core.player
    try:
        body = await request.json()
    except Exception:  # noqa: BLE001 – auch leere Bodies sind erlaubt
        body = {}
    if not isinstance(body, dict):
        body = {}
    action = str(body.get("action", ""))
    try:
        if action in ("pause", "resume", "toggle"):
            if action == "pause":
                player.pause()
            elif action == "resume":
                player.resume()
            else:
                player.toggle()
            return web.json_response({"ok": True, "state": player.state})
        if action in ("skip", "next"):
            return web.json_response({"ok": True, "started": await player.skip()})
        if action == "stop":
            await player.stop()
            return web.json_response({"ok": True})
        if action == "volume":
            return web.json_response({"ok": True, "volume": player.set_volume(int(body["value"]))})
        if action == "seek":
            return web.json_response({"ok": bool(await player.seek(float(body["seconds"])))})
        if action == "enqueue":
            await core.enqueue_key(str(body["key"]), str(body.get("requester", "dashboard")))
            return web.json_response({"ok": True, "queue": list(player.queue)})
        if action == "play":
            track = await core.play_query(str(body["query"]), str(body.get("requester", "dashboard")))
            return web.json_response({"ok": True, "key": track.key})
        if action == "queue_clear":
            return web.json_response({"ok": True, "cleared": player.clear_queue()})
        if action in ("baer_on", "baer_off"):
            # Baer-Buehne an/aus: der Player entscheidet ueber video_enabled.
            return web.json_response({"ok": True, "video": player.set_video(action == "baer_on")})
    except (KeyError, TypeError, ValueError) as exc:
        return web.json_response({"ok": False, "error": f"Ungueltige Parameter: {exc}"}, status=400)
    except MediaError as exc:
        return web.json_response({"ok": False, "error": str(exc)}, status=400)
    return web.json_response({"ok": False, "error": f"Unbekannte Aktion: {action!r}"}, status=404)


async def _events(request: web.Request) -> web.WebSocketResponse:
    """WebSocket: zuerst der volle Status, dann Status-Push alle 0,5 s und
        alle Player-Ereignisse, die Core an seine Zuhörer verteilt."""
    core: Core = request.app[APP_CORE]
    ws = web.WebSocketResponse()
    await ws.prepare(request)
    send_lock = asyncio.Lock()

    async def _send(payload: dict) -> bool:
        async with send_lock:
            if ws.closed:
                return False
            try:
                await ws.send_json(payload)
                return True
            except Exception:  # noqa: BLE001 – Client weg / WebSocket-Netzwerkstoerung
                return False

    async def on_event(typ: str, data: dict) -> None:
        await _send({"type": "event", "event": typ, "data": data})

    core.add_listener(on_event)
    try:
        while True:
            if not await _send({"type": "status", **core.status()}):
                break
            # Wartezeit ist gleich Lesezeit: ein Close vom Client faellt uns so auf,
            # sonst hingee der Handler beim Schliessen in der Endlosschleife.
            try:
                msg = await ws.receive(timeout=STATUS_INTERVAL)
            except asyncio.TimeoutError:
                continue
            if msg.type in (WSMsgType.CLOSE, WSMsgType.CLOSING, WSMsgType.CLOSED,
                            WSMsgType.ERROR):
                break
    except asyncio.CancelledError:
        raise
    except Exception:  # noqa: BLE001 – Kern schon gestoppt o. aehnliches
        log.debug("Event-Push beendet", exc_info=True)
    finally:
        core.remove_listener(on_event)
    return ws


# ------------------------------------------------------------------ App/Server
def create_app(core: Core) -> web.Application:
    app = web.Application(middlewares=[_cors])
    app[APP_CORE] = core
    app.router.add_get("/", _index)
    app.router.add_get("/healthz", _healthz)
    app.router.add_get("/status", _status)
    app.router.add_get("/baer.jpg", _baer_jpg)
    app.router.add_post("/cmd", _cmd)
    app.router.add_get("/events", _events)
    return app


async def serve(core: Core, host: str = "127.0.0.1", port: int = 8765) -> web.AppRunner:
    """HTTP-Server starten; der Rueckgabe-Runner wird spaeter cleaned up."""
    runner = web.AppRunner(create_app(core))
    await runner.setup()
    site = web.TCPSite(runner, host, port)
    await site.start()
    log.info("API laeuft auf http://%s:%d", host, port)
    return runner


# --------------------------------------------------------------- Mini-Dashboard
# F3 kommt spaeter richtig (Tauri); hier nur ein funktionierender Player.
INDEX_HTML = """<!doctype html>
<html lang="de"><head><meta charset="utf-8"><title>DjQwen</title>
<style>
body{background:#141414;color:#eee;font-family:system-ui;display:flex;flex-direction:column;
     align-items:center;gap:14px;padding:48px}
h2{margin:0}#state{color:#888;font-size:14px}
#bar{width:min(480px,90%);height:6px;background:#333;border-radius:3px}
#fill{height:100%;width:0;background:#e33;border-radius:3px}
#time{color:#888;font-size:13px}
button{font-size:20px;padding:8px 18px;border:0;border-radius:8px;background:#2a2a2a;color:#eee}
input[type=range]{width:min(300px,80%)}
</style></head><body>
<h2 id="title">&#8211;</h2><div id="state">?</div>
<div id="bar"><div id="fill"></div></div><div id="time"></div>
<div>
  <button onclick="cmd('toggle')">&#9199;&#65038;</button>
  <button onclick="cmd('skip')">&#9197;</button>
  <button onclick="cmd('stop')">&#9209;</button>
</div>
<input id="vol" type="range" min="0" max="300" onchange="cmd('volume',this.value)">
<script>
async function cmd(action,value){
  const body={action}; if(value!==undefined) body.value=Number(value);
  await fetch('/cmd',{method:'POST',headers:{'Content-Type':'application/json'},
                       body:JSON.stringify(body)});
}
async function poll(){
  try{
    const s=await (await fetch('/status')).json();
    document.getElementById('title').textContent=s.track?s.track.title:'–';
    document.getElementById('state').textContent=s.state+(s.audio_ok?'':' · kein Audio');
    const d=s.duration||0,p=s.position||0;
    document.getElementById('fill').style.width=(d?100*p/d:0)+'%';
    document.getElementById('time').textContent=Math.round(p)+' / '+Math.round(d)+' s';
    document.getElementById('vol').value=s.volume;
  }catch(e){document.getElementById('state').textContent='keine Verbindung';}
}
setInterval(poll,1000);poll();
</script></body></html>
"""
