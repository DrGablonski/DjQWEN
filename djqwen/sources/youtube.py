"""YouTube-Quelle (yt-dlp) – die Lücke, die Jellyfin nicht füllt (WP2, C1–C7).

Alle yt-dlp-Aufrufe sind blockierend und laufen per ``asyncio.to_thread``;
das Modul selbst ist vollständig async. Downloads sind dauerhaft: sie gehen
direkt in den Dauer-Cache (C2/C3), dessen Index über das kleine ``CachePort``
-Protokoll injiziert wird – kein Import aus ``djqwen.library`` (Schichtenregel
docs/REWRITE.md §2), WP5 verkabelt beide bei der Assembly.

Kernpunkte aus dem Vorbild (legacy/djqwen/ytdl.py), portiert und verbessert:
  * Player-Client-Wahl und Cookie-Datei gegen Bot-Walls (C4),
  * Dauer-Limit ``max_song_seconds`` gegen Long-Sets (PLAN §9 „Song-Länge“),
  * Match-Scoring: offizielle Audio/Topic-Kanäle hoch, Live/Cover/Nightcore
    runter (``sources.match``),
  * nur Audio in m4a/opus (C7) mit ID3-/Cover-Tags, soweit yt-dlp ohne
    Fremdboothilfsprogramme taggen kann (C5),
  * Titel/Künstler-Auftrennung bei „Artist - Title“.
"""

from __future__ import annotations

import asyncio
import logging
import os
import re
import shutil
import tempfile
import threading
from dataclasses import dataclass
from typing import Any, Callable, Protocol

from ..model import MediaError, Playable, SourceKind, Track, TrackRef
from .match import match_score, official_channel_bonus, version_penalty

log = logging.getLogger(__name__)

# YouTube-Video-Id: 11 Zeichen aus [A-Za-z0-9_-].
_VIDEO_ID = r"[0-9A-Za-z_-]{11}"
_YT_URL_RE = re.compile(
    r"(?:youtube(?:-music)?\.com/(?:watch\?(?:.*&)?v=|shorts/|live/)"
    r"|youtu\.be/)" + _VIDEO_ID,
    re.IGNORECASE,
)
# „Artist - Title“: Bindestrich mit Leerseiten, Artist nicht überlang.
_ARTIST_TITLE_RE = re.compile(r"^(?P<artist>.{1,60}?)\s+-\s+(?P<title>\S.*)$")


class CachePort(Protocol):
    """Minimaler Ausschnitt des Dauer-Caches (``library.cache.CacheIndex``),
    den die YouTube-Quelle braucht – strukturell erfüllt, ohne Paket-Kopplung."""

    def lookup(self, ref: str) -> str | None: ...
    def touch(self, ref: str) -> bool: ...
    def add(self, ref: str, path: str, *, title: str = "", artist: str = "",
            source: str = "", loudness_lufs: float | None = None) -> str: ...


@dataclass(slots=True)
class YouTubeSettings:
    """Suche und Download mit Defaults; Env liest nur WP5 (REWRITE §2)."""
    search_limit: int = 10              # Treffer pro Suchanfrage bei yt-dlp
    max_song_seconds: int = 600         # 0 = kein Limit (PLAN §9)
    player_client: str = ""             # z. B. "tv" / "android", falls YouTube zickt
    cookies_file: str = ""              # Netscape-Cookies gegen Bot-Walls (C4)
    audio_format: str = "bestaudio[ext=m4a]/bestaudio[ext=webm]/bestaudio/best"
    container: str = "m4a"              # Zielcontainer nach Extraktion: "m4a" | "opus"
    embed_cover: bool = True            # Cover als Bild einbetten (C5)
    write_tags: bool = True             # Artist/Title/Album-JSON (mutagen) einbetten
    socket_timeout: int = 30
    retries: int = 3
    tmp_dir: str = ""                   # Zwischenablage beim Download; leer = System-Tmp


class YouTubeSource:
    """``djqwen.model.Source`` für YouTube/yt-dlp. Eine Instanz ist zustandslos
    (nur Settings + Cache-Port) und kann von mehreren Tasks geteilt werden;
    yt-dlp läuft pro Aufruf in einem eigenen Thread."""

    kind = SourceKind.YOUTUBE

    def __init__(self, settings: YouTubeSettings | None = None,
                 cache: CachePort | None = None) -> None:
        self.settings = settings or YouTubeSettings()
        self.cache = cache
        self._shutdown = threading.Event()     # abort_downloads(): alles abbrechen

    def abort_downloads(self) -> None:
        """Laufende Downloads abbrechen und keine neuen mehr starten (Core.stop). yt-dlp
        bricht beim naechsten Fortschritts-Hook ab."""
        self._shutdown.set()

    # ------------------------------------------------------------ Optionen
    def _base_opts(self) -> dict[str, Any]:
        s = self.settings
        opts: dict[str, Any] = {
            "quiet": True,
            "no_warnings": True,
            "noprogress": True,
            "noplaylist": True,
            "socket_timeout": s.socket_timeout,
            "retries": s.retries,
            "restrictfilenames": True,
            "no_color": True,
        }
        # Viele Seiten blocken Python-TLS mit 403; mit curl_cffi als Chrome
        # auftreten (Vorbild-Kniff, wenn das Extra installiert ist).
        try:
            import curl_cffi  # noqa: F401
            from yt_dlp.networking.impersonate import ImpersonateTarget
            opts["impersonate"] = ImpersonateTarget("chrome")
        except Exception:  # noqa: BLE001
            log.debug("curl_cffi/Impersonation nicht verfuegbar", exc_info=True)
        if s.cookies_file:
            opts["cookiefile"] = s.cookies_file
        if s.player_client:
            opts["extractor_args"] = {"youtube": {"player_client": [s.player_client]}}
        return opts

    @staticmethod
    def video_url(video_id: str) -> str:
        return f"https://www.youtube.com/watch?v={video_id}"

    # -------------------------------------------------------------- Suche
    def _search_sync(self, query: str, limit: int) -> list[Track]:
        import yt_dlp  # hier (nicht oben), damit Tests das Modul mocken können
        opts = self._base_opts()
        opts["extract_flat"] = "in_playlist"
        target = f"ytsearch{max(1, limit)}:{query}"
        try:
            with yt_dlp.YoutubeDL(opts) as ydl:
                info = ydl.extract_info(target, download=False) or {}
        except yt_dlp.utils.DownloadError as exc:
            raise MediaError(f"yt-dlp Fehler: {_clean(exc)}") from exc
        out: list[Track] = []
        for entry in info.get("entries") or []:
            track = self._entry_to_track(entry, query)
            if track is not None:
                out.append(track)
        out.sort(key=lambda t: t.extra.get("score", 0.0), reverse=True)
        return out[:limit]

    def _entry_to_track(self, entry: dict, query: str = "") -> Track | None:
        """Flat-Suchtreffer -> Track; None bei Live-Streams oder zu lang."""
        if not isinstance(entry, dict):
            return None
        vid = str(entry.get("id") or "")
        if not vid:
            return None
        if entry.get("is_live"):
            return None
        duration = float(entry.get("duration") or 0)
        limit = self.settings.max_song_seconds
        if limit > 0 and duration > limit:
            return None  # Long-Sets/Radiomitschnitte taugen nicht als Song (PLAN §9)
        title = str(entry.get("title") or vid)
        channel = str(entry.get("channel") or entry.get("uploader") or "")
        artist, clean_title = split_artist_title(title, channel)
        thumb = str(entry.get("thumbnail") or "") or (
            f"https://i.ytimg.com/vi/{vid}/mqdefault.jpg" if vid else "")
        score = 0.0
        if query:
            score = (match_score(query, title, channel)
                     + official_channel_bonus(channel)
                     + version_penalty(query, title))
        return Track(
            ref=TrackRef(SourceKind.YOUTUBE, vid),
            title=clean_title, artist=artist,
            duration=duration,
            artwork_url=thumb if thumb.startswith(("http://", "https://")) else "",
            extra={"url": self.video_url(vid), "channel": channel, "score": score},
        )

    async def available(self) -> bool:
        """Offline-Diagnose (G2): yt-dlp-Modul importierbar? Echte
        Netzwerkprüfung bleibt der WP5-Diagnose überlassen."""
        try:
            import yt_dlp  # noqa: F401
            return True
        except Exception:  # noqa: BLE001
            return False

    async def search(self, query: str, limit: int = 20) -> list[Track]:
        query = (query or "").strip()
        if not query:
            return []
        return await asyncio.to_thread(self._search_sync, query, limit)

    # ------------------------------------------------------------ Metadaten
    def _extract_sync(self, target: str) -> dict:
        import yt_dlp
        opts = self._base_opts()
        opts["extract_flat"] = False
        try:
            with yt_dlp.YoutubeDL(opts) as ydl:
                info = ydl.extract_info(target, download=False)
        except yt_dlp.utils.DownloadError as exc:
            raise MediaError(f"yt-dlp Fehler: {_clean(exc)}") from exc
        if not info:
            raise MediaError("Keine Infos zu diesem Link bekommen.")
        if info.get("_type") == "playlist":
            entries = [e for e in (info.get("entries") or []) if e]
            if not entries:
                raise MediaError("Die Playlist ist leer oder nicht lesbar.")
            return self._extract_sync(str(entries[0].get("url")
                                          or entries[0].get("webpage_url") or ""))
        return info

    async def get(self, ref: TrackRef) -> Track | None:
        if ref.source is not SourceKind.YOUTUBE:
            return None
        try:
            info = await asyncio.to_thread(self._extract_sync, self.video_url(ref.id))
        except MediaError as exc:
            log.info("YouTube-Details zu %s nicht ladbar: %s", ref.id, exc)
            return None
        return self._entry_to_track(info)

    # ------------------------------------------------------------ Download
    def _download_opts(self, dest_dir: str, progress: Callable[[float], None]
                       | None) -> dict[str, Any]:
        s = self.settings
        opts = self._base_opts()
        postprocessors: list[dict[str, Any]] = [
            # Nur Audio, Zielcontainer C7: m4a (AAC) oder opus.
            {"key": "FFmpegExtractAudio", "preferredcodec": s.container,
             "preferredquality": "0"},
        ]
        if s.write_tags or s.embed_cover:
            # Artist/Title/Album direkt per ffmpeg in den Container (C5).
            postprocessors.append({"key": "FFmpegMetadata", "add_metadata": True})
        if s.embed_cover:
            # Cover als Bild einbetten; dazu muss yt-dlp das Thumbnail erst
            # laden (writethumbnail unten).
            postprocessors.append({"key": "EmbedThumbnail"})
        opts.update({
            "outtmpl": os.path.join(dest_dir, "%(id)s.%(ext)s"),
            "format": s.audio_format,
            "overwrites": True,
            "postprocessors": postprocessors,
        })
        if s.embed_cover:
            opts["writethumbnail"] = True
        if progress is not None:
            opts["progress_hooks"] = [_make_progress_hook(progress)]
        return opts

    def _download_sync(self, track: Track, dest_dir: str,
                       progress: Callable[[float], None] | None,
                       cancel: threading.Event | None = None) -> str:
        import yt_dlp
        opts = self._download_opts(dest_dir, progress)
        shutdown = self._shutdown
        cancelled_cls = getattr(yt_dlp.utils, "DownloadCancelled", _DownloadAborted)

        def aborted() -> bool:
            return shutdown.is_set() or (cancel is not None and cancel.is_set())

        def abort_hook(_d: dict) -> None:
            # yt-dlp ruft die Hooks waehrend des Downloads laufend auf: hier abbrechen
            if aborted():
                raise cancelled_cls("Download abgebrochen")
        opts["progress_hooks"] = [abort_hook, *opts.get("progress_hooks", [])]
        target = str(track.extra.get("url") or self.video_url(track.ref.id))
        if aborted():
            raise MediaError("Download abgebrochen")
        try:
            with yt_dlp.YoutubeDL(opts) as ydl:
                info = ydl.extract_info(target, download=True)
                path = ydl.prepare_filename(info) if info else ""
        except Exception as exc:  # noqa: BLE001
            if aborted():
                raise MediaError("Download abgebrochen") from exc
            if isinstance(exc, yt_dlp.utils.DownloadError):
                raise MediaError(f"Download fehlgeschlagen: {_clean(exc)}") from exc
            raise
        path = _locate_result(path, dest_dir, track.ref.id)
        return path

    async def materialize(self, track: Track,
                          progress: Callable[[float], None] | None = None) -> Playable:
        """Nur Audio (m4a/opus) in den Dauer-Cache laden; Fortschritt per
        Callback (0..1, wird aus dem yt-dlp-Thread aufgerufen – muss
        thread-sicher sein, WP5 leitet auf den Event-Loop weiter)."""
        if track.ref.source is not SourceKind.YOUTUBE:
            raise MediaError(f"Kein YouTube-Titel: {track.ref}")
        ref = str(track.ref)
        if self.cache is not None:
            hit = await asyncio.to_thread(self.cache.lookup, ref)
            if hit:
                try:      # LRU: zuletzt benutzt, nicht nur zuletzt geladen
                    await asyncio.to_thread(self.cache.touch, ref)
                except Exception:  # noqa: BLE001 – Statistik, nie ein Abspielhindernis
                    log.debug("Cache-touch %s fehlgeschlagen", ref, exc_info=True)
                return Playable(track=track, location=hit, is_local=True)
        dest_dir = self.settings.tmp_dir or tempfile.mkdtemp(prefix="djqwen-yt-")
        own_dir = not self.settings.tmp_dir
        try:
            cancel = threading.Event()
            try:
                # Eigener Daemon-Thread statt asyncio.to_thread: der Default-Executor wuerde
                # asyncio.run beim Beenden bis zum Download-Ende aufhalten (SIGTERM haengt).
                path = await _in_daemon_thread(self._download_sync, track, dest_dir,
                                               progress, cancel)
            except asyncio.CancelledError:
                cancel.set()                 # yt-dlp bricht beim naechsten Hook ab
                raise
            if self.cache is not None:
                path = await asyncio.to_thread(
                    self.cache.add, ref, path, title=track.title,
                    artist=track.artist, source=SourceKind.YOUTUBE.value)
            return Playable(track=track, location=path, is_local=True)
        finally:
            # Ohne Cache bliebe sonst nur ein Playable auf einer gelöschten Datei.
            if own_dir and self.cache is not None:
                shutil.rmtree(dest_dir, ignore_errors=True)

    # --------------------------------------------------------- Ähnliches
    def _similar_sync(self, track: Track, limit: int) -> list[Track]:
        import yt_dlp
        opts = self._base_opts()
        opts.update({"extract_flat": "in_playlist", "playlistend": limit + 1,
                     "noplaylist": False})
        vid = track.ref.id
        url = self.video_url(vid) + f"&list=RD{vid}"  # Radio-Mix zum Titel (B6)
        try:
            with yt_dlp.YoutubeDL(opts) as ydl:
                info = ydl.extract_info(url, download=False) or {}
        except Exception as exc:  # noqa: BLE001
            log.info("YouTube-Mix zu %s nicht ladbar: %s", vid, exc)
            return []
        out: list[Track] = []
        for entry in info.get("entries") or []:
            t = self._entry_to_track(entry)
            if t is not None and t.ref.id != vid:
                out.append(t)
        return out[:limit]

    async def similar(self, track: Track, limit: int = 20) -> list[Track]:
        if track.ref.source is not SourceKind.YOUTUBE:
            return []
        try:
            return await asyncio.to_thread(self._similar_sync, track, limit)
        except MediaError:
            return []


# ------------------------------------------------------------------ Helfer
def split_artist_title(title: str, uploader: str = "") -> tuple[str, str]:
    """Titel/Künstler aus „Artist - Title“ trennen.

    Vorrang hat ein sauberes „Artist - Title“-Muster (Künstlerseite kurz und
    nicht selbst wieder ein Satzanfang mit Leerzeichen-Muster); sonst gilt der
    Kanal als Künstler und der Titel bleibt unangetastet. Gibt
    ``(artist, title)`` zurück.
    """
    title = (title or "").strip()
    m = _ARTIST_TITLE_RE.match(title)
    if m and " - " not in m.group("artist"):
        return m.group("artist").strip(), m.group("title").strip()
    return (uploader or "").strip(), title


def find_video_id(text: str) -> str:
    """YouTube-Video-Id aus einer URL; leer, wenn keine passt.

    Nackte 11-Zeichen-Ids werden bewusst nicht erkannt – ein Suchwort wie
    „imagine1998“ sähe genauso aus; der Resolver behandelt das Präfix ``yt:``.
    """
    m = _YT_URL_RE.search((text or "").strip())
    return m.group(0)[-11:] if m else ""


def _make_progress_hook(progress: Callable[[float], None]) -> Callable[[dict], None]:
    """yt-dlp-progress_hook -> normierter Fortschritts-Callback (0..1)."""
    def hook(d: dict) -> None:
        try:
            status = d.get("status")
            if status == "downloading":
                done = float(d.get("downloaded_bytes") or 0)
                total = float(d.get("total_bytes") or d.get("total_bytes_estimate") or 0)
                if total > 0:
                    progress(min(1.0, done / total))
            elif status == "finished":
                progress(1.0)
        except Exception:  # noqa: BLE001 – Callback-Fehler darf den Download nicht kippen
            log.debug("Fortschritts-Callback fehlgeschlagen", exc_info=True)
    return hook


class _DownloadAborted(Exception):
    """Ersatz, falls yt-dlp kein ``DownloadCancelled`` kennt."""


async def _in_daemon_thread(fn: Callable[..., Any], *args: Any) -> Any:
    """``fn(*args)`` in einem Daemon-Thread; das Ergebnis kommt als awaitable zurueck.
    Anders als ``asyncio.to_thread`` haelt ein noch laufender Thread weder
    ``asyncio.run`` (shutdown_default_executor) noch das Prozessende auf."""
    loop = asyncio.get_running_loop()
    fut: asyncio.Future = loop.create_future()

    def deliver(ok: bool, value: Any) -> None:
        if fut.done():
            return
        if ok:
            fut.set_result(value)
        else:
            fut.set_exception(value)

    def run() -> None:
        try:
            res: Any = fn(*args)
            ok = True
        except BaseException as exc:  # noqa: BLE001 – an den Aufrufer weiterreichen
            res, ok = exc, False
        try:
            loop.call_soon_threadsafe(deliver, ok, res)
        except RuntimeError:             # Loop schon zu
            pass

    threading.Thread(target=run, name="djqwen-yt-download", daemon=True).start()
    return await fut


def _locate_result(path: str, dest_dir: str, video_id: str) -> str:
    """Die fertige Audiodatei finden – nach Extraktion/Merging weicht die
    Endung manchmal von ``prepare_filename`` ab (Vorbild-Kniff)."""
    if path and os.path.exists(path):
        return path
    if path:
        stem = os.path.splitext(path)[0]
        for ext in (".m4a", ".opus", ".ogg", ".mp3", ".webm", ".mka"):
            cand = stem + ext
            if os.path.exists(cand):
                return cand
    try:
        candidates = sorted(
            (os.path.join(dest_dir, f) for f in os.listdir(dest_dir)
             if f.startswith(video_id)),
            key=os.path.getmtime, reverse=True)
    except OSError:
        candidates = []
    if not candidates:
        raise MediaError("Download wurde beendet, aber keine Datei gefunden.")
    return candidates[0]


def _clean(exc: Exception) -> str:
    text = str(exc).replace("\n", " ")
    return (text[:300] + "…") if len(text) > 300 else text
