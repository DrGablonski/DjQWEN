"""Jellyfin-Musikclient – Hauptquelle von DjQwen (WP2).

Schlanker async-Client über die Jellyfin-REST-API (nur aiohttp + stdlib).
Aufbau:

* ``JellyfinClient``  – gemeinsamer Transport: eine aiohttp-Session mit
  Timeouts, Auth-Köpfe, Fehlerübersetzung. Wird von ``JellyfinSource``
  (interface ``djqwen.model.Source``) und ``JellyfinLibrary`` (Browse +
  Play-Reporting) geteilt; WP5 verdrahtet beide mit demselben Client.
* ``JellyfinSettings`` – alle Verbindungs-/Verhaltenseinstellungen mit
  Defaults; Umgebungsvariablen liest nur WP5.

Auth-Entscheidung (Referenz: legacy/djqwen/jellyfin.py, developer.jellyfin.org):
  * Standard-Kopf ist ``Authorization: MediaBrowser Token="…"`` – funktioniert
    seit 10.8 und ist ab Jellyfin 12 die einzige garantiert akzeptierte Form.
  * Zusätzlich senden wir ``X-Emby-Token``: 10.x-Server mit Legacy-Option
    nehmen ihn, 12+ ignoriert ihn schlicht – nie ein Konflikt.
  * Der Schlüssel verlässt den Kern NIE: Streams öffnet PyAV mit denselben
    Auth-Köpfen (``Playable.headers`` -> FFmpeg-Option ``headers``), die URL
    bleibt schlüsselfrei (sie landet in Fehlermeldungen/Logs). Bilder holt der
    eigene Proxy (``/api/v1/artwork/jellyfin:<id>``) per Kopf; ``artwork_url``
    ist deshalb dieser relative Proxy-Pfad (gegen die API-Basis auflösen,
    mit Token).
"""

from __future__ import annotations

import asyncio
import logging
import uuid
from dataclasses import dataclass
from typing import Any
from urllib.parse import quote, urlencode

import aiohttp

from ..model import MediaError, Playable, SourceKind, Track, TrackRef

log = logging.getLogger(__name__)

# Jellyfin zählt Zeit in Ticks (1 Tick = 100 ns).
TICKS_PER_SECOND = 10_000_000

# Ziel für transkodierte Wiedergabe: MP3 in Radioundqualität – reicht für
# Lautsprecher, unnötige CPU-Last auf dem Jellyfin-Server vermeiden.
TRANSCODE_CONTAINER = "mp3"
TRANSCODE_BITRATE = 192_000

# Mac-taugliche Audio-Container/Codecs (Direct Play ohne Transcoding):
# AVFoundation/PyAV-Safe Liste (Direct Play nur bei Mac-tauglichen Codecs, sonst Transcoding).
DIRECT_PLAY_CONTAINERS = frozenset({
    "mp3", "aac", "m4a", "mp4", "m4b", "alac", "wav", "wave", "aiff", "aif",
    "flac",
})

# Referenz von Jellyfins NormalizationGain (DtoService: ``-18f - item.LUFS``,
# „-18 LUFS reference, same as ReplayGain 2.0“): gain = referenz - gemessen,
# also gemessen = referenz - gain. Plausibler LUFS-Bereich für Musik.
RG_REFERENCE_LUFS = -18.0

# Eigener Artwork-Proxy (djqwen/api/artwork.py) – relativ zur API-Basis.
ARTWORK_PROXY_PATH = "/api/v1/artwork/"

_LUFS_PLAUSIBLE = (-60.0, -1.0)


class JellyfinError(MediaError):
    """Jellyfin nicht erreichbar, abgelehnt oder mit unerwarteter Antwort.

    Erbt von ``model.MediaError`` (RuntimeError), damit Quellenfehler der
    Source-Schnittstelle einheitlich gefangen werden koennen.
    """


@dataclass(slots=True)
class JellyfinSettings:
    """Verbindung und Verhalten eines Jellyfin-Servers (Defaults ohne Env)."""
    url: str = ""                       # z. B. "http://nas.local:8096"
    api_key: str = ""
    timeout: float = 15.0               # Gesamt-Timeout pro Anfrage, Sekunden
    connect_timeout: float = 5.0
    libraries: tuple[str, ...] = ()     # Bibliotheksnamen; leer = alle
    prefer_direct: bool = False         # True: Direct Stream erzwingen (wie Vorbild)
    # False: Codec-Check – Mac-tauglich? direct : Transcoding.
    report_play: bool = True            # Play-Counts zurueckschreiben (B4)
    transcode_container: str = TRANSCODE_CONTAINER
    transcode_bitrate: int = TRANSCODE_BITRATE
    artwork_max_width: int = 800
    client_version: str = "0.1"

    @property
    def configured(self) -> bool:
        return bool(self.url.strip() and self.api_key.strip())


# ------------------------------------------------------------------ Mapping
def _gain_to_lufs(gain: float | None) -> float | None:
    """ReplayGain-Normalisierungsgewinn (dB) -> integrierte Lautheit (LUFS).

    ``measured = RG_REFERENCE_LUFS - gain``. Unplausible Ergebnisse (z. B.
    weil der Server einen anderen Zielwert wie 89 LUFS verwendet) liefern
    None – die Engine misst dann selbst."""
    if gain is None:
        return None
    try:
        lufs = RG_REFERENCE_LUFS - float(gain)
    except (TypeError, ValueError):
        return None
    if not (_LUFS_PLAUSIBLE[0] <= lufs <= _LUFS_PLAUSIBLE[1]):
        return None
    return lufs


def _item_loudness(item: dict) -> float | None:
    """Lautheit aus ReplayGain-Tags oder NormalizationGain des Servers holen."""
    for src in (item.get("MediaSources") or []):
        if not isinstance(src, dict):
            continue
        rg = src.get("ReplayGain")
        if isinstance(rg, dict) and rg.get("TrackGain") is not None:
            lufs = _gain_to_lufs(rg.get("TrackGain"))
            if lufs is not None:
                return lufs
    if item.get("NormalizationGain") is not None:
        return _gain_to_lufs(item.get("NormalizationGain"))
    return None


def _to_track(item: Any, settings: JellyfinSettings | None = None) -> Track | None:
    """BaseItemDto (PascalCase) -> model.Track; None ohne Id oder für
    nicht abspielbare Container-Typen aus InstantMix/Suche."""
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
    genres = tuple(str(g) for g in (item.get("Genres") or []) if g)
    year = item.get("ProductionYear")
    extra: dict[str, Any] = {"item_type": itype}
    for field, attr in (("Bpm", "bpm"), ("BPM", "bpm"), ("Energy", "energy"),
                        ("MusicalKey", "key"), ("InitialKey", "key")):
        if isinstance(item.get(field), (str, int, float)):
            extra[attr] = str(item[field])
    if item.get("AlbumId"):
        extra["album_id"] = str(item["AlbumId"])
    if item.get("PrimaryImageTag"):
        extra["image_tag"] = str(item["PrimaryImageTag"])
    for key in ("Container", "Codec", "IndexNumber", "ParentIndexNumber"):
        if item.get(key) is not None:
            extra[key.lower()] = item[key]
    return Track(
        ref=TrackRef(SourceKind.JELLYFIN, item_id),
        title=name or item_id,
        artist=artist,
        album=album,
        duration=float(ticks) / TICKS_PER_SECOND,
        artwork_url=_artwork_url(item, settings),
        year=int(year) if isinstance(year, (int, float)) else None,
        genres=genres,
        loudness_lufs=_item_loudness(item),
        extra=extra,
    )


def _artwork_url(item: dict, settings: JellyfinSettings | None) -> str:
    """Relativer Pfad auf den eigenen Artwork-Proxy (``/api/v1/artwork/jellyfin:<id>``).
    Der Proxy holt das Bild mit Auth-Kopf (eigenes Bild, sonst das
    des Albums) – so steht der Jellyfin-Schlüssel in keinem Track-JSON, keiner DB-Zeile
    und keinem Event."""
    if not (settings and settings.configured):
        return ""
    if not (item.get("PrimaryImageTag") or item.get("AlbumId")):
        return ""
    item_id = str(item.get("Id") or "")
    if not item_id:
        return ""
    return jellyfin_artwork_path(item_id)


def jellyfin_artwork_path(item_id: str) -> str:
    return ARTWORK_PROXY_PATH + "jellyfin:" + quote(str(item_id), safe="")


def _browse_dict(item: Any, settings: JellyfinSettings | None = None) -> dict | None:
    """BaseItemDto (Album/Kuenstler/Playlist) -> JSON-foehige Browse-Zeile im
    API-Format: ``{id, name, artist?, year?,
    artwork_url?, track_count?}``; None ohne Id."""
    if not isinstance(item, dict):
        return None
    item_id = str(item.get("Id") or "")
    if not item_id:
        return None
    name = str(item.get("Name") or "")
    row: dict[str, Any] = {"id": item_id, "name": name}
    artist = str(item.get("AlbumArtist") or "")
    if not artist:
        artist = ", ".join(str(a) for a in (item.get("Artists") or []) if a)
    if artist:
        row["artist"] = artist
    year = item.get("ProductionYear")
    if isinstance(year, (int, float)):
        row["year"] = int(year)
    url = _artwork_url(item, settings)
    if url:
        row["artwork_url"] = url
    if item.get("ChildCount") is not None:
        try:
            row["track_count"] = int(item["ChildCount"])
        except (TypeError, ValueError):
            pass
    return row


def _browse_dicts(data: Any, settings: JellyfinSettings | None = None) -> list[dict]:
    if isinstance(data, dict):
        data = data.get("Items")
    out: list[dict] = []
    for raw in data or []:
        row = _browse_dict(raw, settings)
        if row is not None:
            out.append(row)
    return out


def _tracks(data: Any, settings: JellyfinSettings | None = None) -> list[Track]:
    """QueryResult (10.x: {"Items": [...]}) oder nacktes Array (12.x bei
    /Items/Latest) -> Track-Liste, ohne Einträge ohne Id."""
    if isinstance(data, dict):
        data = data.get("Items")
    out: list[Track] = []
    for raw in data or []:
        t = _to_track(raw, settings)
        if t is not None:
            out.append(t)
    return out


# ---------------------------------------------------------------- Transport
class JellyfinClient:
    """Gemeinsamer aiohttp-Transport: eine Session, klare Timeouts, Fehler
    als ``JellyfinError``. Wird von Source und Library geteilt::

        client = JellyfinClient(JellyfinSettings(url=..., api_key=...))
        async with client:
            source = JellyfinSource(client)
            library = JellyfinLibrary(client)
    """

    CLIENT_NAME = "DjQwen"

    def __init__(self, settings: JellyfinSettings) -> None:
        self.settings = settings
        self.base_url = (settings.url or "").rstrip("/")
        self._session: aiohttp.ClientSession | None = None
        self._play_session: str = ""          # läuft durch start -> stop durch
        self._lib_ids: list[str] | None = None  # cache für Bibliotheks-Ids

    # ------------------------------------------------------------- session
    def _http(self) -> aiohttp.ClientSession:
        if self._session is None or self._session.closed:
            timeout = aiohttp.ClientTimeout(total=self.settings.timeout,
                                            connect=min(5.0, self.settings.connect_timeout))
            self._session = aiohttp.ClientSession(timeout=timeout)
        return self._session

    def _headers(self) -> dict[str, str]:
        key = self.settings.api_key
        client = (f'Client="{self.CLIENT_NAME}", Device="{self.CLIENT_NAME}", '
                  f'DeviceId="djqwen", Version="{self.settings.client_version}"')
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
    async def request(self, method: str, path: str, params: dict | None = None,
                      body: dict | None = None, allow_404: bool = False) -> Any:
        """Ein API-Aufruf; Antwort als JSON (None bei 204/leer/erlaubter 404)."""
        if not self.settings.configured:
            raise JellyfinError("Jellyfin ist nicht konfiguriert (url + api_key).")
        url = self.base_url + path
        try:
            async with self._http().request(method, url, params=params, json=body,
                                            headers=self._headers()) as resp:
                if resp.status == 404 and allow_404:
                    return None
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
        return await self.request("GET", "/System/Info") or {}

    async def available(self) -> bool:
        """Diagnose-Helfer (G2): konfiguriert UND erreichbar?"""
        if not self.settings.configured:
            return False
        try:
            await self.health()
            return True
        except JellyfinError as exc:
            log.info("Jellyfin nicht verfügbar: %s", exc)
            return False

    # ----------------------------------------------------- bibliotheken
    async def _parent_ids(self) -> list[str]:
        """Item-Ids der in settings.libraries genannten Bibliotheken; leer =
        alle. /Library/VirtualFolders braucht Admin-Rechte – ohne gilt still:
        nicht weiter einschränken."""
        if not self.settings.libraries:
            return []
        if self._lib_ids is None:
            try:
                folders = await self.request("GET", "/Library/VirtualFolders") or []
            except JellyfinError as exc:
                log.warning("Bibliotheken nicht filterbar (%s) – alle Libraries.", exc)
                self._lib_ids = []
                return self._lib_ids
            wanted = {n.casefold() for n in self.settings.libraries}
            self._lib_ids = [str(f["ItemId"]) for f in folders
                             if isinstance(f, dict)
                             and str(f.get("Name") or "").casefold() in wanted
                             and f.get("ItemId")]
            if not self._lib_ids:
                log.warning("Keine Jellyfin-Bibliothek passte zu %s.", self.settings.libraries)
        return self._lib_ids

    async def scoped(self, path: str, params: dict[str, str], limit: int) -> list[Track]:
        """GET auf einen Items-Endpunkt, pro konfigurierter Bibliothek mit
        ParentId; mehrere Bibliotheken werden der Reihe nach abgefragt und
        ohne Duplikate zusammengeführt."""
        parents = await self._parent_ids() or [""]
        tracks: list[Track] = []
        seen: set[str] = set()
        errors: list[JellyfinError] = []
        for parent in parents:
            query = dict(params)
            if parent:
                query["ParentId"] = parent
            try:
                data = await self.request("GET", path, params=query)
            except JellyfinError as exc:
                errors.append(exc)
                continue
            for track in _tracks(data, self.settings):
                if track.ref.id not in seen:
                    seen.add(track.ref.id)
                    tracks.append(track)
        if not tracks and errors:
            raise errors[0]
        return tracks[:limit]

    async def item(self, item_id: str) -> dict | None:
        """Rohes BaseItemDto inkl. MediaSources/Lautheit; None, wenn es die
        Id nicht gibt."""
        return await self.request(
            "GET", f"/Items/{quote(item_id, safe='')}",
            {"Fields": "PrimaryImageTag,MediaSources,ProviderIds,NormalizationGain"},
            allow_404=True)

    async def raw_items(self, path: str, params: dict[str, str],
                        limit: int) -> list[dict]:
        """Wie ``scoped``, aber ohne Track-Umwandlung: rohe BaseItemDto-Listen
        (für Browse-Ansichten, die keine Titel sind: Alben/Künstler/Playlists).
        Mehrere Bibliotheken werden ohne Duplikate zusammengeführt."""
        parents = await self._parent_ids() or [""]
        out: list[dict] = []
        seen: set[str] = set()
        errors: list[JellyfinError] = []
        for parent in parents:
            query = dict(params)
            if parent:
                query["ParentId"] = parent
            try:
                data = await self.request("GET", path, params=query)
            except JellyfinError as exc:
                errors.append(exc)
                continue
            if isinstance(data, dict):
                data = data.get("Items")
            for item in data or []:
                if isinstance(item, dict) and item.get("Id") \
                        and str(item["Id"]) not in seen:
                    seen.add(str(item["Id"]))
                    out.append(item)
        if not out and errors:
            raise errors[0]
        return out[:limit]

    # ------------------------------------------------------------- stream
    def stream_url(self, track_id: str, transcode: bool) -> str:
        """Abspiel-URL für einen Audio-Titel (GET /Audio/{id}/stream).

        Direct (``Static=true``): Originaldatei, Player erhält sie per
        Range-Request wie eine Datei. Transkodiert: MP3 mit festem
        Bitrate-Deckel (AudioCodec/Container/BitRate steuern den Fallback).
        Ohne Schlüssel: die Engine sendet ``stream_headers()`` (siehe Modul-Kopf).
        """
        params: dict[str, str] = {}
        if transcode:
            params.update({"Container": self.settings.transcode_container,
                           "AudioCodec": self.settings.transcode_container,
                           "AudioBitRate": str(self.settings.transcode_bitrate)})
        else:
            params["Static"] = "true"
        return (f"{self.base_url}/Audio/{quote(str(track_id), safe='')}/stream?"
                + urlencode(params))

    def stream_headers(self) -> dict[str, str]:
        """Auth-Köpfe für das Öffnen der Stream-URL durch PyAV/FFmpeg."""
        return self._headers()

    def wants_transcode(self, item: dict | None) -> bool:
        """Codec-Check: Direct Play nur bei Mac-tauglichen Containern."""
        if self.settings.prefer_direct:
            return False
        if not item:
            return False  # ohne Details: dem Player die Originaldatei geben
        for src in (item.get("MediaSources") or []):
            if not isinstance(src, dict):
                continue
            containers = {c.lower() for c in str(src.get("Container") or "").split(",") if c}
            codecs = {c.lower() for c in str(src.get("Codecs") or "").split(",") if c}
            if containers and not (containers & DIRECT_PLAY_CONTAINERS):
                continue
            if codecs and not (codecs & DIRECT_PLAY_CONTAINERS):
                continue
            return False
        return True


# -------------------------------------------------------------------- Source
class JellyfinSource:
    """Jellyfin als ``djqwen.model.Source`` (Suche, Metadaten, Stream, Ähnliche)."""

    kind = SourceKind.JELLYFIN

    def __init__(self, client: JellyfinClient) -> None:
        self.client = client
        self.settings = client.settings

    async def available(self) -> bool:
        return await self.client.available()

    async def search(self, query: str, limit: int = 20) -> list[Track]:
        """Volltextsuche über Titel, Alben und Künstler (GET /Items)."""
        query = (query or "").strip()
        if not query:
            return []
        return await self.client.scoped("/Items", {
            "searchTerm": query,
            "IncludeItemTypes": "Audio,MusicAlbum,MusicArtist",
            "Recursive": "true",
            "Limit": str(limit),
        }, limit)

    async def get(self, ref: TrackRef) -> Track | None:
        if ref.source is not SourceKind.JELLYFIN:
            return None
        item = await self.client.item(ref.id)
        return _to_track(item, self.settings) if item else None

    async def materialize(self, track: Track,
                          progress=None) -> Playable:
        """Direct-Stream-URL, oder Transcoding-URL wenn der Original-Codec
        dem Mac nicht zuzumuten ist. Kein Download: ``is_local``
        ist immer False, die Engine öffnet die URL selbst (PyAV/Range)."""
        if track.ref.source is not SourceKind.JELLYFIN:
            raise MediaError(f"Kein Jellyfin-Titel: {track.ref}")
        item = await self.client.item(track.ref.id)
        enriched = _to_track(item, self.settings) if item else None
        if enriched is not None:
            # Reiche Details (Lautheit/Artwork) übernehmen, UI-Metadaten lassen
            track = enriched
        transcode = self.client.wants_transcode(item)
        return Playable(track=track,
                        location=self.client.stream_url(track.ref.id, transcode),
                        is_local=False, headers=self.client.stream_headers())

    async def similar(self, track: Track, limit: int = 20) -> list[Track]:
        """„Radio wie dieser Titel“ (B6) über den InstantMix-Endpunkt; fällt
        auf /Items/{id}/Similar zurück, wenn der Server den Mix nicht kennt."""
        if track.ref.source is not SourceKind.JELLYFIN:
            return []
        item_id = quote(track.ref.id, safe="")
        try:
            data = await self.client.request("GET", "/Items/InstantMix", {
                "Ids": track.ref.id,
                "IncludeItemTypes": "Audio",
                "Recursive": "true",
                "Limit": str(limit),
            })
        except JellyfinError as exc:
            log.info("InstantMix nicht nutzbar (%s) – Similar fallback.", exc)
            try:
                data = await self.client.request("GET", f"/Items/{item_id}/Similar",
                                                 {"Limit": str(limit)})
            except JellyfinError as exc2:
                log.info("Similar ebenfalls fehlgeschlagen: %s", exc2)
                return []
        out = [t for t in _tracks(data, self.settings)
               if t.extra.get("item_type", "Audio") == "Audio"
               and t.ref.id != track.ref.id]
        return out[:limit]


# ------------------------------------------------------------------- Library
class JellyfinLibrary:
    """Browse-Endpunkte der API und Play-Reporting (B4).

    Rueckgabeformate: Kuenstler/Alben/Playlists als JSON-foehige Dicts
    ``{id, name, artist?, year?, artwork_url?, track_count?}``, alle
    Titel-Listen als ``model.Track``. Alle Listen akzeptieren
    ``limit``/``offset`` (offset wird an Jellyfin als ``StartIndex``
    durchgereicht; bei ``random`` ist Verschieben bedeutungslos und wird
    ignoriert). Rein async, thread-safe nur innerhalb eines asyncio-Loops
    (aiohttp-Session).
    """

    def __init__(self, client: JellyfinClient) -> None:
        self.client = client
        self.settings = client.settings

    # --------------------------------------------------------------- browse
    # Kuenstler/Alben/Playlists liefern JSON-foehige Dicts im API-Format
    # ({id, name, artist?, year?, artwork_url?,
    # track_count?}); Alle Titel-Listen sind model.Track-Objekte.

    async def artists(self, limit: int = 100, offset: int = 0) -> list[dict]:
        items = await self.client.raw_items("/Artists", {
            "Limit": str(limit), "StartIndex": str(offset), "SortBy": "SortName",
        }, limit)
        return [r for r in (_browse_dict(i, self.settings) for i in items) if r]

    async def albums(self, limit: int = 100, offset: int = 0,
                     artist_id: str | None = None) -> list[dict]:
        """Alben, optional gefiltert nach Kuenstler-Id (Kategorie-Filter der UI)."""
        params = {"IncludeItemTypes": "MusicAlbum", "Recursive": "true",
                  "SortBy": "SortName", "StartIndex": str(offset),
                  "Limit": str(limit), "Fields": "ChildCount"}
        if artist_id:
            params["AlbumArtistIds"] = artist_id
        items = await self.client.raw_items("/Items", params, limit)
        return [r for r in (_browse_dict(i, self.settings) for i in items) if r]

    async def album(self, album_id: str) -> dict | None:
        """Einzelnes Album als Browse-Zeile; None, wenn es die Id nicht gibt."""
        item = await self.client.request(
            "GET", f"/Items/{quote(album_id, safe='')}",
            {"Fields": "PrimaryImageTag,ChildCount"}, allow_404=True)
        return _browse_dict(item, self.settings) if item else None

    async def album_tracks(self, album_id: str, limit: int = 200,
                           offset: int = 0) -> list[Track]:
        return await self.client.scoped("/Items", {
            "IncludeItemTypes": "Audio", "Recursive": "true",
            "AlbumIds": album_id,
            "SortBy": "ParentIndexNumber,IndexNumber,SortName",
            "StartIndex": str(offset), "Limit": str(limit),
        }, limit)

    async def playlists(self, limit: int = 100, offset: int = 0) -> list[dict]:
        """Jellyfin-Playlists als Liste (B5). Seit 10.8 sind Playlists normale
        Items der Art ``Playlist``; das alte ``/Users/{id}/Playlists`` wurde
        entfernt – /Items läuft auf 10.8 bis 12 gleich."""
        items = await self.client.raw_items("/Items", {
            "IncludeItemTypes": "Playlist", "Recursive": "true",
            "StartIndex": str(offset), "Limit": str(limit), "Fields": "ChildCount",
        }, limit)
        return [r for r in (_browse_dict(i, self.settings) for i in items) if r]

    async def playlist(self, playlist_id: str) -> dict | None:
        """Einzelne Playlist-Kopfzeile; None, wenn es die Id nicht gibt."""
        item = await self.client.request(
            "GET", f"/Items/{quote(playlist_id, safe='')}",
            {"Fields": "PrimaryImageTag,ChildCount"}, allow_404=True)
        return _browse_dict(item, self.settings) if item else None

    async def playlist_tracks(self, playlist_id: str, limit: int = 500,
                              offset: int = 0) -> list[Track]:
        data = await self.client.request(
            "GET", f"/Playlists/{quote(playlist_id, safe='')}/Items",
            {"Limit": str(limit), "StartIndex": str(offset)})
        return _tracks(data, self.settings)[:limit]

    async def recent(self, limit: int = 20, offset: int = 0) -> list[Track]:
        """Zuletzt hinzugefügt – /Items mit Sortierung nach Erfassungsdatum
        (unterstützt wie die anderen Endpunkte StartIndex)."""
        return await self.client.scoped("/Items", {
            "IncludeItemTypes": "Audio", "Recursive": "true",
            "SortBy": "DateCreated", "SortOrder": "Descending",
            "StartIndex": str(offset), "Limit": str(limit),
        }, limit)

    async def random(self, limit: int = 10, offset: int = 0) -> list[Track]:
        return await self.client.scoped("/Items", {
            "IncludeItemTypes": "Audio", "Recursive": "true",
            "SortBy": "Random", "Limit": str(limit),
        }, limit)

    # ------------------------------------------------------- play reporting
    def _play_body(self, track_id: str, position_ms: int) -> dict:
        # ItemId/PositionTicks/PlaySessionId heißen in 10.x wie 12.x gleich;
        # CanPlay ist nur 10.x bekannt (PlayingDto), 12.x ignoriert unbekannte
        # Felder -> gefahrlos mitgeschickt.
        return {"ItemId": track_id, "PlaySessionId": self._play_session_id(),
                "PositionTicks": int(position_ms) * TICKS_PER_SECOND // 1000,
                "CanPlay": True, "CanSeek": True, "IsPaused": False}

    def _play_session_id(self) -> str:
        if not self.client._play_session:
            self.client._play_session = str(uuid.uuid4())
        return self.client._play_session

    async def report_start(self, track_id: str, position_ms: int = 0) -> None:
        """Beginn melden (POST /Sessions/Playing), damit „Zuletzt gespielt“
        (B4) und der Jetzt-läuft-Bildschirm im Jellyfin stimmen."""
        if not self.settings.report_play:
            return
        self.client._play_session = str(uuid.uuid4())
        await self.client.request("POST", "/Sessions/Playing",
                                  body=self._play_body(track_id, position_ms))

    async def report_progress(self, track_id: str, position_ms: int) -> None:
        """Fortschritt nachlegen (POST /Sessions/Playing/Progress)."""
        if not self.settings.report_play or not self.client._play_session:
            return
        await self.client.request("POST", "/Sessions/Playing/Progress",
                                  body=self._play_body(track_id, position_ms))

    async def report_stop(self, track_id: str, position_ms: int = 0) -> None:
        """Ende melden (POST /Sessions/Playing/Stopped) – schließt die
        Session-Meldung ab und löst die Play-Zählung aus."""
        if not self.settings.report_play:
            return
        await self.client.request("POST", "/Sessions/Playing/Stopped",
                                  body=self._play_body(track_id, position_ms))
        self.client._play_session = ""
