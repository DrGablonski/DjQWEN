"""Fixtures fuer die HTTP-E2E-Tests gegen einen laufenden Kern (siehe ci/e2e/stack.py).

Die Tests laufen nur unter ``stack.py``: die Adresse kommt aus ``DJQWEN_E2E_URL``. Alle Tests
teilen sich einen Kern-Prozess; jeder Test stoppt vorher die Wiedergabe und leert die Queue.
"""

from __future__ import annotations

import asyncio
import json
import os
from typing import Any

import aiohttp
import pytest

BASE = os.environ.get("DJQWEN_E2E_URL", "")


def pytest_collection_modifyitems(config, items):
    if not BASE:
        skip = pytest.mark.skip(reason="nur unter ci/e2e/stack.py (DJQWEN_E2E_URL fehlt)")
        for item in items:
            item.add_marker(skip)


class Api:
    """Duenner HTTP-Client wie die App ihn benutzt: JSON rein, JSON raus, Status pruefen."""

    def __init__(self, session: aiohttp.ClientSession) -> None:
        self.s = session

    async def call(self, method: str, path: str, status: int = 200, **kw) -> Any:
        async with self.s.request(method, BASE + "/api/v1" + path, **kw) as r:
            text = await r.text()
            assert r.status == status, (method, path, r.status, text[:300])
            return json.loads(text) if text else None

    async def get(self, path: str, status: int = 200, **kw) -> Any:
        return await self.call("GET", path, status, **kw)

    async def post(self, path: str, body: dict | None = None, status: int = 200) -> Any:
        return await self.call("POST", path, status, json=body)

    async def wait_state(self, pred, timeout: float = 20.0) -> dict:
        loop = asyncio.get_running_loop()
        end = loop.time() + timeout
        st: dict = {}
        while loop.time() < end:
            st = await self.get("/state")
            if pred(st):
                return st
            await asyncio.sleep(0.1)
        raise AssertionError(f"Zustand nicht erreicht, zuletzt: {st.get('state')} "
                             f"{(st.get('track') or {}).get('title')}")


class Events:
    """WebSocket ``/api/v1/events`` mitschneiden (Hintergrund-Task)."""

    def __init__(self, ws: aiohttp.ClientWebSocketResponse) -> None:
        self.ws = ws
        self.events: list[dict] = []
        self.task = asyncio.create_task(self._run())

    async def _run(self) -> None:
        async for msg in self.ws:
            if msg.type == aiohttp.WSMsgType.TEXT:
                self.events.append(json.loads(msg.data))

    async def wait(self, pred, timeout: float = 20.0):
        loop = asyncio.get_running_loop()
        end = loop.time() + timeout
        while loop.time() < end:
            res = pred(self.events)
            if res:
                return res
            await asyncio.sleep(0.05)
        raise AssertionError(f"Ereignis nicht gesehen; Typen: "
                             f"{[e['type'] for e in self.events][-40:]}")

    def tracks(self) -> list[str]:
        return [e["data"]["track"]["title"] for e in self.events
                if e["type"] == "track" and e["data"].get("track")]

    async def close(self) -> None:
        await self.ws.close()
        self.task.cancel()


@pytest.fixture
async def api():
    async with aiohttp.ClientSession(timeout=aiohttp.ClientTimeout(total=30)) as s:
        a = Api(s)
        await a.post("/player/stop")
        await a.call("DELETE", "/queue")
        await a.post("/player/mode", {"shuffle": False, "repeat": "off", "dj_mode": False})
        yield a


@pytest.fixture
async def events(api):
    ws = await api.s.ws_connect(BASE + "/api/v1/events")
    ev = Events(ws)
    try:
        yield ev
    finally:
        await ev.close()
