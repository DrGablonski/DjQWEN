"""Offline-Tests für die lokalen API-Endpunkte und das Core-Assembly (M1).

Kein echtes Netzwerk, kein Audio-Geraet: Core laeuft mit skip_audio, als Titel
dient eine lokal erzeugte Tondatei (wie in test_player.py), der WebSocket wird
ueber aiohttp.test_utils angesprochen.
"""
from __future__ import annotations

import asyncio
import json

import numpy as np
import pytest
from aiohttp.test_utils import TestClient, TestServer

av = pytest.importorskip("av")

from djqwen.api import create_app  # noqa: E402
from djqwen.config import Config  # noqa: E402
from djqwen.core import Core, _direct_resolved  # noqa: E402
from djqwen.store import Track  # noqa: E402

SR = 48000


# --------------------------------------------------------------- Hilfsdinge
def _tone(path: str, seconds: float = 1.2) -> None:
    with av.open(path, "w") as box:
        stream = box.add_stream("aac", rate=SR)
        step = 1024
        for start in range(0, int(seconds * SR), step):
            t = (start + np.arange(step)) / SR
            val = (8000 * np.sin(2 * np.pi * 300.0 * t)).astype(np.int16)
            arr = np.repeat(val, 2).reshape(1, -1)
            frame = av.AudioFrame.from_ndarray(arr, format="s16", layout="stereo")
            frame.sample_rate = SR
            frame.pts = start
            for pkt in stream.encode(frame):
                box.mux(pkt)
        for pkt in stream.encode():
            box.mux(pkt)


async def _make_core(tmp_path):
    """Kern ohne Audio, ohne Jellyfin, ohne Video/Baer/Ansage."""
    cfg = Config(data_dir=str(tmp_path), enable_video=False, crossfade_seconds=0.0,
                 baer_enabled=False, ansage_enabled=False)
    core = Core(cfg)
    await core.start(skip_audio=True)
    return core


async def _client(core) -> TestClient:
    client = TestClient(TestServer(create_app(core)))
    await client.start_server()
    return client


def _file_track(core, tmp_path) -> str:
    """Lokale Tondatei als bekannter, spielbarer Titel im Store."""
    path = str(tmp_path / "tone.m4a")
    _tone(path)
    core.store._tracks["t"] = Track(key="t", url="", title="Ton")
    core.store.set_file("t", path)
    return "t"


# ------------------------------------------------------------------- Core
def test_direct_resolved_only_for_yt_keys():
    r = _direct_resolved(" yt: dQw4w9WgXcQ ")
    assert r is not None and r.key == "youtube:dQw4w9WgXcQ"
    assert "dQw4w9WgXcQ" in r.url
    assert _direct_resolved("irgendein suchbegriff") is None


async def test_core_status_fields_without_audio(tmp_path):
    core = await _make_core(tmp_path)
    try:
        st = core.status()
        assert st["state"] == "stopped" and st["track"] is None
        assert st["audio_ok"] is False and st["jellyfin"] is False
        assert isinstance(st["cache_bytes"], int) and st["queue"] == []
        assert isinstance(st["baer"], bool) and st["baer"] is False   # ohne Video/Publikum
        assert isinstance(st["bpm"], (int, float)) and st["bpm"] == 0  # Beat-Uhr kennt nichts
    finally:
        await core.stop()


async def test_play_key_finished_and_event_listeners_get_json(tmp_path):
    core = await _make_core(tmp_path)
    key = _file_track(core, tmp_path)
    events: list[tuple[str, dict]] = []

    async def on_event(typ, data):
        events.append((typ, data))

    core.add_listener(on_event)
    try:
        track = await core.play_key(key, "test")
        assert track.title == "Ton"
        for _ in range(400):                       # bis das Stueck durch ist
            await asyncio.sleep(0.05)
            if core.player.state == "stopped" and events:
                break
        names = [t for t, _ in events]
        assert "queue-empty" in names             # normales Ende
        for _, data in events:                    # Zuhoerer sehen nur JSON-taugliches
            if "track" in data and data["track"] is not None:
                assert isinstance(data["track"], dict)
        json.dumps(core.status())                 # Status ist serialisierbar
    finally:
        await core.stop()


# --------------------------------------------------------------------- API
async def test_healthz_status_and_cors(tmp_path):
    core = await _make_core(tmp_path)
    client = await _client(core)
    try:
        r = await client.get("/healthz")
        assert r.status == 200 and await r.json() == {"ok": True}
        assert r.headers["Access-Control-Allow-Origin"] == "*"
        r = await client.get("/status")
        assert r.status == 200
        assert (await r.json())["state"] == "stopped"
        r = await client.request("OPTIONS", "/cmd")
        assert r.status == 204
        assert r.headers["Access-Control-Allow-Origin"] == "*"
    finally:
        await client.close()
        await core.stop()


async def test_cmd_actions(tmp_path, monkeypatch):
    from djqwen.ytdl import MediaError as YtdlError

    async def boom(query):                      # ohne Netz: Suche schlägt fehl
        raise YtdlError("offline")

    core = await _make_core(tmp_path)
    monkeypatch.setattr(core.resolver, "resolve_async", boom)
    client = await _client(core)

    async def cmd(payload):
        r = await client.post("/cmd", json=payload)
        return r.status, await r.json()

    try:
        assert await cmd({"action": "volzel"}) == (404, {"ok": False,
                                                         "error": "Unbekannte Aktion: 'volzel'"})
        s, j = await cmd({"action": "volume"})               # Parameter fehlt
        assert s == 400 and j["ok"] is False
        s, j = await cmd({"action": "volume", "value": 120})
        assert s == 200 and j["volume"] == 120 and core.player.volume == 120
        s, j = await cmd({"action": "toggle"})               # ohne Titel: nichts passiert
        assert s == 200 and j["state"] == "stopped"
        s, j = await cmd({"action": "play", "query": "irgendwas"})  # ohne Netz: Suchfehler
        assert s == 400 and j["ok"] is False                 # MediaError -> 400, kein Crash
        s, j = await cmd({"action": "enqueue", "key": "yt:abc123"})
        assert s == 200 and ["youtube:abc123", "dashboard"] in j["queue"]
        assert core.store.get("youtube:abc123") is not None   # Stub im Store angelegt
        s, j = await cmd({"action": "queue_clear"})
        assert s == 200 and j["cleared"] == 1
    finally:
        await client.close()
        await core.stop()


async def test_websocket_pushes_status_and_events(tmp_path):
    core = await _make_core(tmp_path)
    key = _file_track(core, tmp_path)
    client = await _client(core)
    try:
        async with client.ws_connect("/events") as ws:
            first = json.loads((await ws.receive(timeout=5)).data)
            assert first["type"] == "status" and first["state"] == "stopped"
            assert "bpm" in first and isinstance(first["baer"], bool)  # aus gleicher Quelle

            await core.play_key(key)
            seen_events = set()
            for _ in range(200):                  # Status-Pushes und Ereignisse lesen
                msg = json.loads((await ws.receive(timeout=20)).data)
                if msg["type"] == "event":
                    seen_events.add(msg["event"])
                    if msg["event"] == "queue-empty":
                        break
            assert "queue-empty" in seen_events
    finally:
        await client.close()
        await core.stop()


async def test_baer_jpg_endpoint(tmp_path):
    """Ohne fliessendes Video ist deterministisch kein Baer-Bild da -> 404.

    Akzeptiert wird zusaendlich ein 200 mit echtem JPEG, falls der Test-Hub
    wider Erwarten doch Bilder sieht; beide Pfade inklusive CORS gecheckt."""
    core = await _make_core(tmp_path)          # ohne Video/Baer: keine Frames
    client = await _client(core)
    try:
        r = await client.get("/baer.jpg")
        assert r.headers["Access-Control-Allow-Origin"] == "*"
        if r.status == 200:
            assert r.content_type == "image/jpeg" and r.body.startswith(b"\xff\xd8")
        else:
            assert r.status == 404 and (await r.json()) == {"ok": False}
    finally:
        await client.close()
        await core.stop()


async def test_cmd_baer_on_off(tmp_path):
    core = await _make_core(tmp_path)          # enable_video=False -> erst aus
    client = await _client(core)
    try:
        assert core.player.video_enabled is False
        s = await client.post("/cmd", json={"action": "baer_on"})
        j = await s.json()
        assert s.status == 200 and j["ok"] is True and j["video"] is True
        assert core.player.video_enabled is True
        s = await client.post("/cmd", json={"action": "baer_off"})
        j = await s.json()
        assert s.status == 200 and j["video"] is False
        assert core.player.video_enabled is False
    finally:
        await client.close()
        await core.stop()
