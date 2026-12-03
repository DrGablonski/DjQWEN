"""Artwork-Proxy: holt Cover serverseitig (Jellyfin mit Key), skaliert und cacht auf Platte.

Reihenfolge je Quelle:
- ``jellyfin:<id>``: ``/Items/<id>/Images/Primary`` (Auth-Kopf), sonst das Album des Titels.
- ``youtube:<id>``: eingebettetes Cover der Cache-Datei (offline), sonst die gespeicherte
  ``artwork_url`` bzw. das YouTube-Thumbnail.
- ``file:<pfad>``: eingebettetes Cover (PyAV, ``attached_pic``).
"""

from __future__ import annotations

import asyncio
import hashlib
import io
import logging
import os
from typing import TYPE_CHECKING
from urllib.parse import quote

from djqwen.model import SourceKind, TrackRef

if TYPE_CHECKING:
    from djqwen.app import Core

log = logging.getLogger(__name__)

MAX_BYTES = 10 * 1024 * 1024


class ArtworkStore:
    def __init__(self, core: "Core") -> None:
        self.core = core
        self._locks: dict[str, asyncio.Lock] = {}

    @property
    def directory(self) -> str:
        return self.core.config.artwork_dir

    def _path(self, ref: str, size: int) -> str:
        key = hashlib.sha1(f"{ref}|{size}".encode()).hexdigest()
        return os.path.join(self.directory, key[:2], key + ".jpg")

    async def get(self, ref: str, size: int = 0) -> bytes | None:
        """JPEG-Bytes oder None (kein Cover)."""
        size = max(0, min(2048, int(size)))
        path = self._path(ref, size)
        if os.path.isfile(path):
            return await asyncio.to_thread(_read, path)
        lock = self._locks.setdefault(path, asyncio.Lock())
        async with lock:
            if os.path.isfile(path):
                return await asyncio.to_thread(_read, path)
            try:
                raw = await self._fetch(ref)
            except asyncio.CancelledError:
                raise
            except Exception as exc:  # noqa: BLE001 – Cover ist nie kritisch
                log.info("Cover %s nicht ladbar: %s", ref, exc)
                raw = None
            finally:
                self._locks.pop(path, None)
            if not raw:
                return None
            try:
                data = await asyncio.to_thread(_to_jpeg, raw, size)
            except Exception as exc:  # noqa: BLE001
                log.info("Cover %s nicht lesbar: %s", ref, exc)
                return None
            await asyncio.to_thread(_write, path, data)
            return data

    # ------------------------------------------------------------ Quellen
    async def _fetch(self, ref: str) -> bytes | None:
        tref = TrackRef.parse(ref)
        if tref.source is SourceKind.JELLYFIN:
            return await self._jellyfin(tref.id)
        if tref.source is SourceKind.YOUTUBE:
            return await self._youtube(ref, tref.id)
        if tref.source is SourceKind.FILE:
            path = tref.id
            files = self.core.files
            # nur Dateien unter den freigegebenen Wurzeln (kein Lesen beliebiger Pfade)
            if files is not None and files.allowed(path) and os.path.isfile(path):
                return await asyncio.to_thread(embedded_cover, path)
        return None

    async def _jellyfin(self, item_id: str) -> bytes | None:
        client = self.core.jellyfin_client
        if client is None:
            return None
        data = await self._http_get(
            f"{client.base_url}/Items/{quote(item_id, safe='')}/Images/Primary",
            headers=client._headers())
        if data:
            return data
        item = await client.item(item_id)
        album = str((item or {}).get("AlbumId") or "")
        if album and album != item_id:
            return await self._http_get(
                f"{client.base_url}/Items/{quote(album, safe='')}/Images/Primary",
                headers=client._headers())
        return None

    async def _youtube(self, ref: str, vid: str) -> bytes | None:
        core = self.core
        if core.cache is not None:
            path = await asyncio.to_thread(core.cache.lookup, ref)
            if path:
                data = await asyncio.to_thread(embedded_cover, path)
                if data:
                    return data
        url = ""
        if core.db is not None:
            track = await asyncio.to_thread(core.db.get_track, ref)
            url = track.artwork_url if track is not None else ""
        if not url:
            url = f"https://i.ytimg.com/vi/{quote(vid, safe='')}/hqdefault.jpg"
        return await self._http_get(url)

    async def _http_get(self, url: str, headers: dict[str, str] | None = None) -> bytes | None:
        http = self.core.http
        if http is None or not url.startswith(("http://", "https://")):
            return None
        async with http.get(url, headers=headers) as resp:
            if resp.status != 200:
                return None
            if (resp.content_length or 0) > MAX_BYTES:
                return None
            data = await resp.content.read(MAX_BYTES + 1)
            return data if 0 < len(data) <= MAX_BYTES else None


# --------------------------------------------------------------------------- Helfer
def _read(path: str) -> bytes:
    with open(path, "rb") as fh:
        return fh.read()


def _write(path: str, data: bytes) -> None:
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "wb") as fh:
        fh.write(data)
    os.replace(tmp, path)


def _to_jpeg(raw: bytes, size: int) -> bytes:
    from PIL import Image
    with Image.open(io.BytesIO(raw)) as img:
        img = img.convert("RGB")
        if size > 0 and max(img.size) > size:
            img.thumbnail((size, size))
        out = io.BytesIO()
        img.save(out, "JPEG", quality=88)
        return out.getvalue()


def embedded_cover(path: str) -> bytes | None:
    """Eingebettetes Cover (attached picture) einer Audiodatei, sonst None."""
    try:
        import av
        with av.open(path) as box:
            for stream in box.streams.video:
                for packet in box.demux(stream):
                    data = bytes(packet)
                    if data:
                        return data
                    break
    except Exception:  # noqa: BLE001
        log.debug("Kein Cover in %s", path, exc_info=True)
    return None
