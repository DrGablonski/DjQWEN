"""Testhilfen fuer API-/Integrationstests (offline): Fake-Jellyfin- und Fake-LLM-Server,
gemocktes yt-dlp und ein Core-Bauer mit ``NullOutput``. Wie ``djqwen.audio.testing`` im Paket,
damit ``tests/api`` und ``tests/integration`` sie gemeinsam nutzen koennen."""

from __future__ import annotations

import io
import json
import os
import shutil
import sys
import types
from pathlib import Path
from typing import Any

from aiohttp import web

from djqwen.audio.testing import write_tone
from djqwen.config import Config

# --------------------------------------------------------------------------- Jellyfin
JF_KEY = "jf-test-key"
JF_TRACKS = {
    "t1": {"Name": "Nightcall", "AlbumArtist": "Kavinsky", "Album": "OutRun", "freq": 330},
    "t2": {"Name": "Midnight City", "AlbumArtist": "M83", "Album": "Hurry Up", "freq": 440},
    "t3": {"Name": "Tech Noir", "AlbumArtist": "Gunship", "Album": "Gunship", "freq": 550},
}


def png_bytes(color=(200, 30, 120), size=(64, 64)) -> bytes:
    from PIL import Image
    buf = io.BytesIO()
    Image.new("RGB", size, color).save(buf, "PNG")
    return buf.getvalue()


class FakeJellyfin:
    """Minimaler Jellyfin-Server: Suche, Items, Browse, Bilder, Stream (WAV), Sessions."""

    def __init__(self, media_dir: Path, seconds: float = 4.0) -> None:
        self.requests: list[tuple[str, str, dict]] = []    # (method, path, body)
        self.stream_queries: list[dict] = []
        self.files: dict[str, Path] = {}
        for tid, meta in JF_TRACKS.items():
            self.files[tid] = write_tone(media_dir / f"jf-{tid}.wav",
                                         [(seconds, meta["freq"], 0.4)])
        self.seconds = seconds

    def item(self, tid: str) -> dict:
        meta = JF_TRACKS[tid]
        return {"Id": tid, "Name": meta["Name"], "Type": "Audio", "Album": meta["Album"],
                "AlbumArtist": meta["AlbumArtist"], "Artists": [meta["AlbumArtist"]],
                "AlbumId": "a1", "PrimaryImageTag": "x",
                "RunTimeTicks": int(self.seconds * 10_000_000), "Container": "wav",
                "MediaSources": [{"Container": "wav", "Codecs": "pcm_f32le"}]}

    def app(self) -> web.Application:
        app = web.Application()

        def authed(request: web.Request) -> bool:
            return (JF_KEY in request.headers.get("Authorization", "")
                    or request.query.get("ApiKey") == JF_KEY)

        @web.middleware
        async def auth(request, handler):
            if not authed(request):
                return web.json_response({}, status=401)
            return await handler(request)
        app.middlewares.append(auth)

        async def info(_r):
            return web.json_response({"ServerName": "fake-nas", "Version": "10.10.0"})

        async def items(r):
            types_ = r.query.get("IncludeItemTypes", "")
            if types_ == "MusicAlbum":
                return web.json_response({"Items": [
                    {"Id": "a1", "Name": "OutRun", "Type": "MusicAlbum",
                     "AlbumArtist": "Kavinsky", "ChildCount": 3, "PrimaryImageTag": "x"}]})
            if types_ == "Playlist":
                return web.json_response({"Items": [
                    {"Id": "p1", "Name": "Synthwave", "Type": "Playlist", "ChildCount": 2}]})
            term = r.query.get("searchTerm", "").lower()
            hits = [self.item(t) for t, m in JF_TRACKS.items()
                    if not term or term in (m["Name"] + " " + m["AlbumArtist"]).lower()]
            return web.json_response({"Items": hits})

        async def artists(_r):
            return web.json_response({"Items": [{"Id": "ar1", "Name": "Kavinsky"}]})

        async def item(r):
            iid = r.match_info["id"]
            if iid in JF_TRACKS:
                return web.json_response(self.item(iid))
            if iid == "a1":
                return web.json_response({"Id": "a1", "Name": "OutRun", "Type": "MusicAlbum",
                                          "AlbumArtist": "Kavinsky", "ChildCount": 3})
            if iid == "p1":
                return web.json_response({"Id": "p1", "Name": "Synthwave", "Type": "Playlist"})
            return web.json_response({}, status=404)

        async def image(r):
            if r.match_info["id"] != "a1":
                return web.Response(status=404)
            return web.Response(body=png_bytes(), content_type="image/png")

        async def mix(_r):
            return web.json_response({"Items": [self.item(t) for t in JF_TRACKS]})

        async def playlist_items(_r):
            return web.json_response({"Items": [self.item("t1"), self.item("t2")]})

        async def stream(r):
            self.stream_queries.append(dict(r.query))
            # Wie ein echter Kern es tun soll: Schluessel nur im Header, nie in der URL
            if "ApiKey" in r.query or JF_KEY not in r.headers.get("Authorization", ""):
                return web.Response(status=401)
            tid = r.match_info["id"]
            if tid not in self.files:
                return web.Response(status=404)
            return web.FileResponse(self.files[tid])

        async def sessions(r):
            body = await r.json()
            self.requests.append((r.method, r.path, body))
            return web.Response(status=204)

        app.router.add_get("/System/Info", info)
        app.router.add_get("/Items", items)
        app.router.add_get("/Artists", artists)
        app.router.add_get("/Items/InstantMix", mix)
        app.router.add_get("/Items/{id}/Images/Primary", image)
        app.router.add_get("/Items/{id}", item)
        app.router.add_get("/Playlists/{id}/Items", playlist_items)
        app.router.add_get("/Audio/{id}/stream", stream)
        for p in ("/Sessions/Playing", "/Sessions/Playing/Progress", "/Sessions/Playing/Stopped"):
            app.router.add_post(p, sessions)
        return app

    def session_paths(self) -> list[str]:
        return [p for _m, p, _b in self.requests]


# --------------------------------------------------------------------------- LLM
class FakeLlm:
    """OpenAI-kompatibler Fake: „spiel X“ -> Tool-Call ``play`` (when=end), danach Antwort."""

    def __init__(self) -> None:
        self.calls: list[dict] = []

    def app(self) -> web.Application:
        app = web.Application()

        async def chat(r):
            body = await r.json()
            self.calls.append(body)
            msgs = body.get("messages") or []
            last = msgs[-1] if msgs else {}

            def reply(content=None, tool_calls=None):
                msg: dict[str, Any] = {"role": "assistant", "content": content}
                if tool_calls:
                    msg["tool_calls"] = tool_calls
                return web.json_response({"choices": [{"message": msg,
                                                       "finish_reason": "stop"}]})

            if last.get("role") == "tool":
                return reply("Alles klar, ist eingereiht!")
            text = str(last.get("content") or "")
            if body.get("tools") and text.lower().startswith("spiel "):
                args = {"query": text[6:].strip(), "when": "end"}
                return reply(None, [{"id": "call_1", "type": "function", "function": {
                    "name": "play", "arguments": json.dumps(args)}}])
            return reply("Hier ist DJ Kwen.")

        app.router.add_post("/v1/chat/completions", chat)
        return app


# --------------------------------------------------------------------------- yt-dlp
class FakeYoutubeDL:
    """yt-dlp-Ersatz: Suche liefert feste Treffer, Download schreibt einen Ton (WAV)."""

    entries: list[dict] = [
        {"id": "yt000000001", "title": "Kavinsky - Nightcall (Official Video)",
         "channel": "Kavinsky", "duration": 4},
        {"id": "yt000000002", "title": "The Midnight - Sunset", "channel": "The Midnight",
         "duration": 4},
    ]
    downloads: list[str] = []
    fail = False

    def __init__(self, opts: dict) -> None:
        self.opts = opts

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False

    def extract_info(self, target, download=False):
        if FakeYoutubeDL.fail:
            raise sys.modules["yt_dlp"].utils.DownloadError("kein Netz")
        if str(target).startswith("ytsearch"):
            return {"entries": [dict(e) for e in FakeYoutubeDL.entries]}
        vid = str(target).rsplit("=", 1)[-1]
        entry = next((dict(e) for e in FakeYoutubeDL.entries if e["id"] == vid),
                     {"id": vid, "title": vid, "duration": 4})
        if download:
            out = self.opts["outtmpl"].replace("%(id)s", vid).replace("%(ext)s", "wav")
            write_tone(out, [(float(entry.get("duration") or 4), 660, 0.4)])
            for hook in self.opts.get("progress_hooks") or []:
                hook({"status": "downloading", "downloaded_bytes": 50, "total_bytes": 100})
                hook({"status": "finished"})
            FakeYoutubeDL.downloads.append(vid)
            entry["_path"] = out
        return entry

    def prepare_filename(self, info):
        return info.get("_path", "")


def install_fake_yt_dlp(monkeypatch) -> type[FakeYoutubeDL]:
    mod = types.ModuleType("yt_dlp")
    utils = types.ModuleType("yt_dlp.utils")

    class DownloadError(Exception):
        pass
    utils.DownloadError = DownloadError
    mod.utils = utils
    mod.YoutubeDL = FakeYoutubeDL
    monkeypatch.setitem(sys.modules, "yt_dlp", mod)
    monkeypatch.setitem(sys.modules, "yt_dlp.utils", utils)
    FakeYoutubeDL.downloads = []
    FakeYoutubeDL.fail = False
    return FakeYoutubeDL


# --------------------------------------------------------------------------- Config
def make_config(tmp_path: Path, **overrides: Any) -> Config:
    """Config mit allen Pfaden unter ``tmp_path`` (keine echte Nutzerkonfiguration)."""
    env = {"DJQWEN_DATA_DIR": str(tmp_path / "data"), "DJQWEN_CACHE_DIR": str(tmp_path / "cache"),
           "DJQWEN_LOG_DIR": str(tmp_path / "logs")}
    cfg = Config.load(tmp_path / "keine-config.toml", env)
    cfg.piper_voice = ""
    cfg.crossfade_seconds = 1.0
    cfg.health_interval = 3600.0
    for k, v in overrides.items():
        setattr(cfg, k, v)
    return cfg


# --------------------------------------------------------------------------- Harness
TOKEN = "test-token-123"


class Harness:
    """Echter Core (NullOutput) + API-Testclient + Fake-Jellyfin/LLM/yt-dlp + lokale Dateien."""

    def __init__(self, tmp_path: Path, monkeypatch, *, speed: float = 4.0,
                 jellyfin: bool = True, llm: bool = True, seconds: float = 4.0,
                 **cfg: Any) -> None:
        self.tmp_path = tmp_path
        self.monkeypatch = monkeypatch
        self.speed = speed
        self.with_jellyfin = jellyfin
        self.with_llm = llm
        self.seconds = seconds
        self.cfg_overrides = cfg
        self.events: list = []

    async def start(self) -> "Harness":
        from aiohttp.test_utils import TestClient, TestServer

        from djqwen.api import create_app
        from djqwen.app import Core
        from djqwen.audio.output import NullOutput

        self.yt = install_fake_yt_dlp(self.monkeypatch)
        media = self.tmp_path / "media"
        media.mkdir(exist_ok=True)
        self.local = {
            "Alpha": write_tone(media / "Testband - Alpha.wav", [(self.seconds, 300, 0.4)]),
            "Beta": write_tone(media / "Testband - Beta.wav", [(self.seconds, 500, 0.4)]),
            "Gamma": write_tone(media / "Testband - Gamma.wav", [(self.seconds, 700, 0.4)]),
        }
        cfg = make_config(self.tmp_path, file_roots=(str(media),), token=TOKEN)
        self.servers = []
        self.jf = None
        if self.with_jellyfin:
            self.jf = FakeJellyfin(self.tmp_path, self.seconds)
            srv = TestServer(self.jf.app())
            await srv.start_server()
            self.servers.append(srv)
            cfg.jellyfin_url = str(srv.make_url("")).rstrip("/")
            cfg.jellyfin_api_key = JF_KEY
        self.llm = None
        if self.with_llm:
            self.llm = FakeLlm()
            srv = TestServer(self.llm.app())
            await srv.start_server()
            self.servers.append(srv)
            cfg.llm_base_url = str(srv.make_url("/v1"))
            cfg.llm_model = "fake"
            cfg.llm_api_key = "sk-test"
        for k, v in self.cfg_overrides.items():
            setattr(cfg, k, v)
        self.config = cfg
        self.output = NullOutput(speed=self.speed)
        self.core = Core(cfg, output=self.output)
        await self.core.start()
        self.sub = self.core.bus.subscribe(maxsize=10_000)
        self.client = TestClient(TestServer(create_app(self.core, token=TOKEN)))
        await self.client.start_server()
        return self

    @property
    def auth(self) -> dict[str, str]:
        return {"Authorization": f"Bearer {TOKEN}"}

    async def req(self, method: str, path: str, **kw):
        headers = {**self.auth, **kw.pop("headers", {})}
        return await self.client.request(method, "/api/v1" + path, headers=headers, **kw)

    async def json(self, method: str, path: str, status: int = 200, **kw):
        resp = await self.req(method, path, **kw)
        body = await resp.json()
        assert resp.status == status, (resp.status, body)
        return body

    def drain(self) -> list:
        while (ev := self.sub.get_nowait()) is not None:
            self.events.append(ev)
        return self.events

    async def wait_for(self, pred, timeout: float = 10.0, step: float = 0.05):
        import asyncio
        loop = asyncio.get_running_loop()
        end = loop.time() + timeout
        while loop.time() < end:
            self.drain()
            res = pred()
            if res:
                return res
            await asyncio.sleep(step)
        raise AssertionError("Bedingung nicht erfuellt (Timeout)")

    async def close(self) -> None:
        await self.client.close()
        await self.core.stop()
        for srv in self.servers:
            await srv.close()
