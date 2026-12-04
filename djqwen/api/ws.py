"""WebSocket ``/api/v1/events``: zuerst ``state``, dann der Ereignisstrom (Text-Frames).

Jeder Client bekommt ein begrenztes Abo (``events.Subscription``); ein langsamer Client
verliert alte ``position``/``beat``, bremst aber nie den Kern.
"""

from __future__ import annotations

import asyncio
import json
import logging

from aiohttp import WSMsgType, web

from djqwen.events import SubscriptionClosed
from djqwen.model import Event

from .keys import CORE_KEY, WS_KEY

log = logging.getLogger(__name__)

SEND_TIMEOUT = 5.0


async def events(request: web.Request) -> web.WebSocketResponse:
    core = request.app[CORE_KEY]
    ws = web.WebSocketResponse(heartbeat=30.0, max_msg_size=64 * 1024)
    await ws.prepare(request)
    sub = core.bus.subscribe(maxsize=256)
    request.app[WS_KEY].add(ws)

    async def sender() -> None:
        first = Event("state", core.snapshot())
        await asyncio.wait_for(ws.send_str(json.dumps(first.to_json())), SEND_TIMEOUT)
        while not ws.closed:
            ev = await sub.get()
            if ev.type.startswith("_"):
                continue
            await asyncio.wait_for(ws.send_str(json.dumps(ev.to_json(), default=str)),
                                   SEND_TIMEOUT)

    send_task = asyncio.create_task(sender(), name="djqwen-ws-send")

    def _sender_done(_t: asyncio.Task) -> None:
        # Sender tot (Client zu langsam/weg, Kern faehrt runter): Verbindung schliessen,
        # damit auch die Empfangsschleife endet.
        if not ws.closed:
            asyncio.ensure_future(ws.close())

    send_task.add_done_callback(_sender_done)
    try:
        async for msg in ws:          # Client-Nachrichten ignorieren (Ping/Pong macht aiohttp)
            if msg.type == WSMsgType.ERROR:
                break
            if send_task.done():
                break
    finally:
        send_task.cancel()
        try:
            await send_task
        except (asyncio.CancelledError, SubscriptionClosed, ConnectionError,
                asyncio.TimeoutError):
            pass
        except Exception:  # noqa: BLE001
            log.debug("WebSocket-Sender beendet", exc_info=True)
        sub.close()
        request.app[WS_KEY].discard(ws)
        if not ws.closed:
            await ws.close()
    return ws


async def close_all(app: web.Application) -> None:
    for ws in list(app[WS_KEY]):
        try:
            await ws.close(code=1001, message=b"Kern beendet")
        except Exception:  # noqa: BLE001
            log.debug("WebSocket beim Beenden nicht sauber geschlossen", exc_info=True)
