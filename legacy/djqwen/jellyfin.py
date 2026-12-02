"""Jellyfin-Musikclient – Hauptquelle von DjQwen (PLAN.md B1–B6, C1).

Schlanker async-Client über die Jellyfin-REST-API (aiohttp + stdlib, sonst nichts).
Alle Methoden sind async und laufen gegen einen echten Server oder den Fake in
tests/test_jellyfin.py.

Auth-Entscheidung (Kopfzerbrechen wert, Quelle: AuthorizationContext.cs +
developer.jellyfin.org):
  * Der Standard-Anfragekopf ist ``Authorization: MediaBrowser Token="…"`` – das
    funktioniert seit 10.8 und ist seit Jellyfin 12 die EINGIGE Form, die noch
    garantiert akzeptiert wird (Legacy ist dort per Default aus).
  * Zusätzlich senden wir den alten Kopf ``X-Emby-Token``:Servers mit aktivierter
    Legacy-Option (alle 10.x) nehmen ihn, Jellyfin 12+ ignoriert ihn schlicht –
    der Server wertet immer zuerst den MediaBrowser-Kopf, also nie ein Konflikt.
  * Stream-URLs müssen OHNE Kopf auskommen (der Player öffnet nur die URL),
    deshalb dort der Query-Parameter ``ApiKey`` (CamelCase!): die Bindung ist
    case-insensit und gilt in 10.x UND 12.x – das kleine ``api_key`` der Doku
    wäre in 12.0 bereits 401.
"""

from __future__ import annotations

import asyncio
import logging
import uuid
from dataclasses import dataclass
from typing import Any, Optional
from urllib.parse import quote, urlencode

import aiohttp

from .config import Config

log = logging.getLogger(__name__)

# Jellyfin zählt Zeit in Ticks (1 Tick = 100 ns).
TICKS_PER_MS = 10_000

# Ziel für transkodierte Wiedergabe: MP3 in Radioundqualität – reicht für
# Lautsprecher, unnötige CPU-Last auf dem Jellyfin-Server vermeiden.
_TRANSCODE_CONTAINER = "mp3"
_TRANSCODE_BITRATE = 192_000


class JellyfinError(RuntimeError):
    """Jellyfin nicht erreichbar, abgelehnt oder mit unerwarteter Antwort."""


@dataclass
class JfTrack:
    """Ein Such-/Browse-Treffer; für Alben/Künstler/Playlists sind die freien
    Felder leer bzw. mit sich selbst belegt (album == Name bei MusicAlbum)."""

    id: str
    title: str
    artist: str
    album: str
    duration_s: float
    item_type: str = "Audio"


def _to_track(item: Any) -> Optional[JfTrack]:
    """BaseItemDto (PascalCase-Antworten) -> JfTrack; None ohne Id."""
    if not isinstance(item, dict):
        return None
    item_id = str(item.get("Id") or "")
    if not item_id:
        return None
    itype = str(item.get("Type") or "Audio")
    name = str(item.get("Name") or "")
    artist = str(item.get("AlbumArtist") or "")
    if not artist:
        artist = ", ".join(str(a) for a in (item.get("Artists") or []) if a)
    album = str(item.get("Album") or "")
    if itype == "MusicArtist":
        artist, album = name, ""
    elif itype == "MusicAlbum":
        album = album or name
    elif itype == "Playlist":
        album = ""
    ticks = item.get("RunTimeTicks") or 0
    return JfTrack(
        id=item_id, title=name or item_id, artist=artist, album=album,
        duration_s=float(ticks) / 10_000_000, item_type=itype,
    )


def _tracks(data: Any) -> list[JfTrack]:
    """QueryResult (10.x: {"Items": [...]}) oder nacktes Array (12.x bei
    /Items/Latest) -> JfTrack-Liste, ohne Einträge ohne Id."""
    if isinstance(data, dict):
        data = data.get("Items")
    out: list[JfTrack] = []
    for raw in data or []:
        t = _to_track(raw)
        if t:
            out.append(t)
    return out


class JellyfinClient:
    """Ein Satz Verbindungs-/Auth-Einstellungen aus der Config.

    Verwendung::

        async with JellyfinClient(cfg) as jf:
            tracks = await jf.search("daft punk")
    """

    CLIENT_NAME = "DjQwen"
    CLIENT_VERSION = "0.1"

    def __init__(self, cfg: Config) -> None:
        self.cfg = cfg
        self.base_url = (cfg.jellyfin_url or "").rstrip("/")
        self._session: Optional[aiohttp.ClientSession] = None
        self._play_session: str = ""          # läuft durch start -> stop durch
        self._lib_ids: Optional[list[str]] = None  # cache für Bibliotheks-Ids

    # ------------------------------------------------------------- session
    def _http(self) -> aiohttp.ClientSession:
        if self._session is None or self._session.closed:
            timeout = aiohttp.ClientTimeout(total=self.cfg.jellyfin_timeout,
                                            connect=min(5.0, self.cfg.jellyfin_timeout))
            self._session = aiohttp.ClientSession(timeout=timeout)
        return self._session

    def _headers(self) -> dict[str, str]:
        key = self.cfg.jellyfin_api_key
        client = (f'Client="{self.CLIENT_NAME}", Device="{self.CLIENT_NAME}", '
                  f'DeviceId="djqwen", Version="{self.CLIENT_VERSION}"')
        return {"Authorization": f'MediaBrowser {client}, Token="{key}"',
                "X-Emby-Token": key}

    async def close(self) -> None:
        if self._session is not None and not self._session.closed:
            await self._session.close()

    async def __aenter__(self) -> "JellyfinClient":
        return self

    async def __aexit__(self, *exc: Any) -> None:
        await self.close()

    # -------------------------------------------------------------- request
    async def _request(self, method: str, path: str, params: Optional[dict] = None,
                       body: Optional[dict] = None) -> Any:
        if not self.cfg.has_jellyfin():
            raise JellyfinError("Jellyfin ist nicht konfiguriert (JELLYFIN_URL / JELLYFIN_API_KEY).")
        url = self.base_url + path
        try:
            async with self._http().request(method, url, params=params, json=body,
                                            headers=self._headers()) as resp:
                if resp.status in (401, 403):
                    raise JellyfinError(
                        f"Jellyfin hat den API-Key abgelehnt (HTTP {resp.status}).")
                if resp.status == 404:
                    raise JellyfinError(f"Jellyfin: {path} nicht gefunden (HTTP 404).")
                if resp.status >= 400:
                    detail = (await resp.text())[:200].replace("\n", " ")
                    raise JellyfinError(f"Jellyfin HTTP {resp.status} auf {path}: {detail}")
                if resp.status == 204 or resp.content_length == 0:
                    return None  # z. B. die Leerantworten der Session-Meldungen
                try:
                    return await resp.json(content_type=None)
                except (ValueError, aiohttp.ContentTypeError) as exc:
                    raise JellyfinError(f"Jellyfin antwortete auf {path} ohne gültiges JSON.") from exc
        except (aiohttp.ClientError, asyncio.TimeoutError, OSError) as exc:
            # TimeoutError erbt ab py3.11 von OSError; aiohttp.ClientError
            # deckt Verbindungs-/Protokollfehler ab. JellyfinError oben
            # ist eine RuntimeError und landet hier nie.
            raise JellyfinError(f"Jellyfin nicht erreichbar ({self.base_url}): {exc}") from exc

    # --------------------------------------------------------------- diagnose
    async def health(self) -> dict:
        """Serverinfo (Name, Version, …); wirft JellyfinError, wenn nichts ok ist."""
        return await self._request("GET", "/System/Info") or {}

    async def available(self) -> bool:
        """Diagnose-Helfer (G2): konfiguriert UND erreichbar?"""
        if not self.cfg.has_jellyfin():
            return False
        try:
            await self.health()
            return True
        except JellyfinError as exc:
            log.info("Jellyfin nicht verfügbar: %s", exc)
            return False

    # ---------------------------------------------------------------- suche
    async def search(self, query: str, limit: int = 20) -> list[JfTrack]:
        """Volltextsuche über Titel, Alben und Künstler (GET /Items)."""
        query = (query or "").strip()
        if not query:
            return []
        return await self._scoped("/Items", {
            "searchTerm": query,
            "IncludeItemTypes": "Audio,MusicAlbum,MusicArtist",
            "Recursive": "true",
            "Limit": str(limit),
        }, limit)

    # --------------------------------------------------------------- browse
    async def artists(self, limit: int = 100) -> list[JfTrack]:
        return await self._scoped("/Artists", {
            "Limit": str(limit), "SortBy": "SortName",
        }, limit)

    async def albums_for_artist(self, artist_id: str, limit: int = 100) -> list[JfTrack]:
        return await self._scoped("/Items", {
            "IncludeItemTypes": "MusicAlbum", "Recursive": "true",
            "AlbumArtistIds": artist_id, "SortBy": "SortName", "Limit": str(limit),
        }, limit)

    async def album_tracks(self, album_id: str, limit: int = 200) -> list[JfTrack]:
        return await self._scoped("/Items", {
            "IncludeItemTypes": "Audio", "Recursive": "true",
            "AlbumIds": album_id,
            "SortBy": "ParentIndexNumber,IndexNumber,SortName", "Limit": str(limit),
        }, limit)

    async def playlists(self, limit: int = 100) -> list[JfTrack]:
        """Jellyfin-Playlists als Liste (B5). Seit 10.8 listen Playlists normale
        Items der Art ``Playlist``; das alte ``/Users/{id}/Playlists`` wurde
        entfernt – /Items läuft auf 10.8 bis 12 gleich."""
        return await self._scoped("/Items", {
            "IncludeItemTypes": "Playlist", "Recursive": "true", "Limit": str(limit),
        }, limit)

    async def playlist_tracks(self, playlist_id: str, limit: int = 500) -> list[JfTrack]:
        data = await self._request("GET", f"/Playlists/{quote(playlist_id, safe='')}/Items",
                                   {"Limit": str(limit)})
        return _tracks(data)[:limit]

    async def recently_added(self, limit: int = 20) -> list[JfTrack]:
        return await self._scoped("/Items/Latest", {
            "IncludeItemTypes": "Audio", "Limit": str(limit),
        }, limit)

    async def random_tracks(self, limit: int = 10) -> list[JfTrack]:
        return await self._scoped("/Items", {
            "IncludeItemTypes": "Audio", "Recursive": "true",
            "SortBy": "Random", "Limit": str(limit),
        }, limit)

    # ------------------------------------------------------------- stream
    def stream_url(self, track_id: str, prefer_direct: Optional[bool] = None) -> str:
        """Abspiel-URL für einen Audio-Titel (GET /Audio/{id}/stream).

        Direct (``Static=true``): Originaldatei, Player erhält sie per
        Range-Request wie eine Datei. Transkodiert: MP3 mit festem Bitrate-
        Deckel (AudioCodec/Container/BitRate steuern den Fallback in Jellyfin).
        Der Schlüssel steckt als ``ApiKey``-Query-Parameter, damit der Player
        keine Header setzen muss (siehe Modul-Kopf zur Begründung).
        """
        direct = self.cfg.jellyfin_prefer_direct if prefer_direct is None else prefer_direct
        params: dict[str, str] = {"ApiKey": self.cfg.jellyfin_api_key}
        if direct:
            params["Static"] = "true"
        else:
            params.update({"Container": _TRANSCODE_CONTAINER,
                           "AudioCodec": _TRANSCODE_CONTAINER,
                           "AudioBitRate": str(_TRANSCODE_BITRATE)})
        return (f"{self.base_url}/Audio/{quote(str(track_id), safe='')}/stream?"
                + urlencode(params))

    async def fetch_stream(self, track_id: str, prefer_direct: Optional[bool] = None
                           ) -> bytes:
        """Holt den Stream-Body einmal komplett (Tests/Diagnose; der Player
        nutzt später die URL direkt)."""
        resp = await self._http().get(self.stream_url(track_id, prefer_direct))
        try:
            if resp.status != 200:
                raise JellyfinError(f"Stream HTTP {resp.status} für Titel {track_id}.")
            return await resp.read()
        finally:
            resp.release()

    # ------------------------------------------------------- play reporting
    def _play_body(self, track_id: str, position_ms: int) -> dict:
        # ItemId/PositionTicks/PlaySessionId heißen in 10.x wie 12.x gleich;
        # CanPlay ist nur 10.x bekannt (PlayingDto), 12.x ignoriert unbekannte
        # Felder beim Entschlüsseln -> gefahrlos mitgeschickt.
        return {"ItemId": track_id, "PlaySessionId": self._play_session,
                "PositionTicks": int(position_ms) * TICKS_PER_MS,
                "CanPlay": True, "CanSeek": True, "IsPaused": False}

    async def report_play_start(self, track_id: str, position_ms: int = 0) -> None:
        """Beginn melden (POST /Sessions/Playing), damit „Zuletzt gespielt“ (B4)
        und der Jetzt-läuft-Bildschirm im Jellyfin stimmen."""
        if not self.cfg.jellyfin_report_play:
            return
        self._play_session = str(uuid.uuid4())
        await self._request("POST", "/Sessions/Playing", body=self._play_body(track_id, position_ms))

    async def report_play_progress(self, track_id: str, position_ms: int) -> None:
        """Fortschritt nachlegen (POST /Sessions/Playing/Progress)."""
        if not self.cfg.jellyfin_report_play or not self._play_session:
            return
        await self._request("POST", "/Sessions/Playing/Progress",
                            body=self._play_body(track_id, position_ms))

    async def report_play_stop(self, track_id: str, position_ms: int = 0) -> None:
        """Ende melden (POST /Sessions/Playing/Stopped) – schließt die
        Session-Meldung ab und löst die Play-Zählung aus."""
        if not self.cfg.jellyfin_report_play:
            return
        if not self._play_session:
            self._play_session = str(uuid.uuid4())
        await self._request("POST", "/Sessions/Playing/Stopped",
                            body=self._play_body(track_id, position_ms))

    # ----------------------------------------------------- bibliotheken
    async def _parent_ids(self) -> list[str]:
        """Item-Ids der in cfg.jellyfin_libraries genannten Bibliotheken;
        leer = alle. /Library/VirtualFolders braucht Admin-Rechte – ohne
        gilt still: nicht weiter einschränken."""
        if not self.cfg.jellyfin_libraries:
            return []
        if self._lib_ids is None:
            try:
                folders = await self._request("GET", "/Library/VirtualFolders") or []
            except JellyfinError as exc:
                log.warning("Bibliotheken nicht filterbar (%s) – alle Libraries.", exc)
                self._lib_ids = []
                return self._lib_ids
            wanted = {n.casefold() for n in self.cfg.jellyfin_libraries}
            self._lib_ids = [str(f["ItemId"]) for f in folders
                             if str(f.get("Name") or "").casefold() in wanted and f.get("ItemId")]
            if not self._lib_ids:
                log.warning("Keine Jellyfin-Bibliothek passte zu %s.", self.cfg.jellyfin_libraries)
        return self._lib_ids

    async def _scoped(self, path: str, params: dict[str, str], limit: int) -> list[JfTrack]:
        """GET auf einen Items-Endpunkt, pro konfigurierter Bibliothek mit
        ParentId; mehrere Bibliotheken werden der Reihe nach abgefragt und
        ohne Duplikate zusammengeführt."""
        parents = await self._parent_ids() or [""]
        tracks: list[JfTrack] = []
        seen: set[str] = set()
        errors: list[JellyfinError] = []
        for parent in parents:
            query = dict(params)
            if parent:
                query["ParentId"] = parent
            try:
                data = await self._request("GET", path, params=query)
            except JellyfinError as exc:
                errors.append(exc)
                continue
            for track in _tracks(data):
                if track.id not in seen:
                    seen.add(track.id)
                    tracks.append(track)
        if not tracks and errors:
            raise errors[0]
        return tracks[:limit]
