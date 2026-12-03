"""Schluessel fuer die aiohttp-App (eigenes Modul gegen Import-Zyklen)."""

from __future__ import annotations

from typing import TYPE_CHECKING

from aiohttp import web

if TYPE_CHECKING:
    from djqwen.app import Core

    from .artwork import ArtworkStore

CORE_KEY: web.AppKey["Core"] = web.AppKey("core")
TOKEN_KEY: web.AppKey[str] = web.AppKey("token")
ARTWORK_KEY: web.AppKey["ArtworkStore"] = web.AppKey("artwork")
WS_KEY: web.AppKey[set] = web.AppKey("websockets")
