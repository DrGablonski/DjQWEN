"""aiohttp-Anwendung: Middlewares (Fehler, Auth, Origin/Host), Routen, Start/Stopp."""

from __future__ import annotations

import asyncio
import hmac
import ipaddress
import logging
from importlib.metadata import PackageNotFoundError, version
from typing import TYPE_CHECKING, Awaitable, Callable

from aiohttp import web

from djqwen.app import CoreError

from . import routes, ws
from .artwork import ArtworkStore
from .keys import ARTWORK_KEY, CORE_KEY, TOKEN_KEY, WS_KEY

if TYPE_CHECKING:
    from djqwen.app import Core

log = logging.getLogger(__name__)

try:
    __version__ = version("djqwen")
except PackageNotFoundError:  # pragma: no cover – nicht installiert
    __version__ = "0"


Handler = Callable[[web.Request], Awaitable[web.StreamResponse]]

_HTTP_CODES = {400: "bad_request", 401: "unauthorized", 403: "forbidden", 404: "not_found",
               405: "method_not_allowed", 409: "conflict", 413: "too_large",
               415: "unsupported_media_type", 503: "unavailable"}


def error_response(status: int, message: str, code: str) -> web.Response:
    return web.json_response({"error": message, "code": code}, status=status)


@web.middleware
async def error_middleware(request: web.Request, handler: Handler) -> web.StreamResponse:
    try:
        return await handler(request)
    except CoreError as exc:
        return error_response(exc.status, exc.message, exc.code)
    except web.HTTPException as exc:
        if exc.status < 400:
            raise
        if exc.content_type == "application/json":
            raise
        message = exc.text if exc.text and not exc.text.startswith(str(exc.status)) \
            else exc.reason
        return error_response(exc.status, message or exc.reason,
                              _HTTP_CODES.get(exc.status, "http_error"))
    except asyncio.CancelledError:
        raise
    except Exception as exc:  # noqa: BLE001 – nie ein nackter 500er
        log.exception("Unerwarteter Fehler bei %s %s", request.method, request.path)
        return error_response(500, f"Interner Fehler: {exc.__class__.__name__}", "internal")


def _is_loopback_host(host: str) -> bool:
    host = host.strip().lower()
    if host.startswith("["):
        host = host[1:].split("]", 1)[0]
    elif host.count(":") == 1:
        host = host.split(":", 1)[0]
    if host in ("localhost", ""):
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def make_guard_middleware(token: str, allowed_origins: tuple[str, ...], loopback_only: bool):
    allowed = {o.rstrip("/").lower() for o in allowed_origins}

    @web.middleware
    async def guard(request: web.Request, handler: Handler) -> web.StreamResponse:
        # Browser-Zugriffe ablehnen: die App (URLSession) sendet keinen Origin-Kopf.
        origin = request.headers.get("Origin")
        if origin is not None and origin.rstrip("/").lower() not in allowed:
            return error_response(403, "Browser-Zugriff ist nicht erlaubt.", "origin_forbidden")
        if loopback_only and not _is_loopback_host(request.host or ""):
            return error_response(403, "Unerwarteter Host.", "host_forbidden")
        if request.path == "/healthz" or not token:
            return await handler(request)
        given = ""
        auth = request.headers.get("Authorization", "")
        if auth[:7].lower() == "bearer ":
            given = auth[7:].strip()
        elif request.path == "/api/v1/events":
            given = request.query.get("token", "")
        if not given or not hmac.compare_digest(given.encode(), token.encode()):
            return error_response(401, "Token fehlt oder ist falsch.", "unauthorized")
        return await handler(request)

    return guard


async def healthz(request: web.Request) -> web.Response:
    core = request.app[CORE_KEY]
    return web.json_response({"ok": bool(core.started), "version": __version__})


def create_app(core: "Core", *, token: str = "", insecure: bool = False) -> web.Application:
    if not token and not insecure:
        raise ValueError("Ohne Token nur mit insecure=True (--insecure) starten.")
    loopback = _is_loopback_host(core.config.host)
    app = web.Application(
        middlewares=[error_middleware,
                     make_guard_middleware(token, core.config.allowed_origins, loopback)],
        client_max_size=1024 * 1024)
    app[CORE_KEY] = core
    app[TOKEN_KEY] = token
    app[ARTWORK_KEY] = ArtworkStore(core)
    app[WS_KEY] = set()
    app.router.add_get("/healthz", healthz)
    routes.setup(app)
    app.router.add_get("/api/v1/events", ws.events)
    app.on_shutdown.append(ws.close_all)
    return app


async def run_server(core: "Core", *, host: str, port: int, token: str,
                     insecure: bool = False) -> web.AppRunner:
    app = create_app(core, token=token, insecure=insecure)
    runner = web.AppRunner(app, access_log=None, shutdown_timeout=2.0)
    await runner.setup()
    site = web.TCPSite(runner, host, port)
    await site.start()
    return runner

