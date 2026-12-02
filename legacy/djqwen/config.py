"""Konfiguration für DjQwen auf dem Mac – Umgebungsvariablen mit sinnvollen Defaults.

Bewusst ohne Pflichtfelder: DjQwen startet immer (Diagnose zeigt, was fehlt).
Kein Matrix/Call mehr – Musikquelle ist Jellyfin, Fallback ist der YouTube-Cache.
"""

from __future__ import annotations

import os
from dataclasses import dataclass, field


class ConfigError(RuntimeError):
    """Konfiguration fehlt oder ist inkonsistent."""


def _str(name: str, default: str = "") -> str:
    return os.environ.get(name, default).strip()


def _bool(name: str, default: bool) -> bool:
    raw = os.environ.get(name)
    if raw is None or raw.strip() == "":
        return default
    return raw.strip().lower() in {"1", "true", "yes", "on", "ja"}


def _int(name: str, default: int) -> int:
    raw = os.environ.get(name)
    if raw is None or raw.strip() == "":
        return default
    return int(raw)


def _float(name: str, default: float) -> float:
    raw = os.environ.get(name)
    if raw is None or raw.strip() == "":
        return default
    return float(raw)


def _list(name: str, default: tuple[str, ...] = ()) -> tuple[str, ...]:
    raw = os.environ.get(name)
    if raw is None or raw.strip() == "":
        return default
    return tuple(part.strip() for part in raw.split(",") if part.strip())


def _home(*parts: str) -> str:
    return os.path.join(os.path.expanduser("~"), *parts)


# Piper-Stimme, wie sie der `tts`-Befehl auf diesem Rechner nutzt.
_DEFAULT_PIPER_VOICE = _home(".local", "share", "piper-voices", "de_DE-thorsten-medium.onnx")
_DEFAULT_PIPER_BIN = _home(".local", "bin", "piper")


@dataclass
class Config:
    # --- Dateien -----------------------------------------------------------
    # Datenbank, Playlists, Einstellungen.
    data_dir: str = _home("Library", "Application Support", "DjQwen")
    # Dauer-Cache für YouTube-Downloads (C2/C3: hier wird NICHTS nach dem Play geloescht).
    cache_dir: str = _home("Library", "Caches", "DjQwen")
    # Logdateien (Rotations-Logs, G3).
    log_dir: str = _home("Library", "Logs", "DjQwen")
    # Groessenbegrenzung des Caches in MB (0 = unbegrenzt); LRU-Aufraeumung.
    cache_max_mb: int = 20_480

    # --- Jellyfin (Hauptquelle, B1–B6) --------------------------------------
    jellyfin_url: str = ""
    jellyfin_api_key: str = ""
    # Leere Tuple = alle Musikbibliotheken; sonst Namen/Ordner.
    jellyfin_libraries: tuple[str, ...] = ()
    # Moeglichst Direct Play; sonst Jellyfin transkodieren lassen.
    jellyfin_prefer_direct: bool = True
    jellyfin_report_play: bool = True  # Play-Counts zurueckschreiben (B4)
    jellyfin_timeout: float = 10.0

    # --- Quellen-Reihenfolge (C1) -------------------------------------------
    # Kommagetrennt: jf,yt  (jellyfin zuerst) oder yt,jf
    source_order: tuple[str, ...] = ("jf", "yt")

    # --- LLM / DjQwen-KI (D1–D3) --------------------------------------------
    # OpenAI-kompatibel; Profile als JSON-String (llm_profiles_json), API-Keys
    # vorzugsweise als Name einer Umgebungsvariable (api_key_env) statt im Klartext.
    llm_profiles_json: str = ""
    llm_timeout: float = 20.0
    # Wenn die API nicht erreichbar ist: Templates aus moderation.py benutzen (entschieden).
    llm_fallback_templates: bool = True

    # --- Wiedergabe (A1–A9) ---------------------------------------------------
    # CoreAudio-Geraetename fuer die Ausgabe; leer = System-Standardgeraet.
    audio_device: str = ""
    default_volume: int = 60  # 60 = Originalpegel, 300 = 5x Boost
    # Ueberblendung zwischen zwei Titeln (Sekunden, 0 = aus).
    crossfade_seconds: float = 6.0
    fade_in_seconds: float = 0.0

    # --- Video / Baer-DJ (G1) -------------------------------------------------
    enable_video: bool = True
    video_height: int = 480
    video_fps: float = 24.0
    video_bitrate: int = 600_000
    # Baer-DJ als Standard-Visual (entschieden: Look wie im Original).
    baer_enabled: bool = True
    # Baer auch bei Titeln mit eigenem Video; das Video wird dann nicht dekodiert.
    baer_over_video: bool = True
    # Eigenes Bildpaket fuer den Baeren (Ordner mit manifest.json); leer = eingebautes.
    baer_assets: str = ""

    # --- Ansage & Moderation (D2, D4) ----------------------------------------
    ansage_enabled: bool = True
    # Piper-Stimme: Vorrang hat die lokale `tts`-Einrichtung dieses Rechners.
    ansage_voice: str = _DEFAULT_PIPER_VOICE
    piper_bin: str = _DEFAULT_PIPER_BIN
    moderation_enabled: bool = True
    moderation_tz: str = "Europe/Berlin"
    dj_name: str = "DjQwen"
    dj_name_spoken: str = "DJ Kwen"
    # Zurufe mitten im Song (D6); Default aus, bis die LLM-Anbindung laeuft.
    zuruf_enabled: bool = False
    zuruf_every: float = 75.0

    # --- yt-dlp (C4, C7) -------------------------------------------------------
    yt_player_client: str = ""  # z.B. "tv" oder "android", falls YouTube zickt
    yt_cookies_file: str = ""
    audio_format: str = "bestaudio/best"
    video_format: str = ""  # leer -> automatisch aus video_height abgeleitet
    # Laengere YouTube-Titel werden abgelehnt (0 = kein Limit); Jellyfin-Titel sind nie begrenzt.
    max_song_seconds: int = 600

    # --- Dashboard (lokales UI, F3) -------------------------------------------
    web_enabled: bool = True
    web_host: str = "127.0.0.1"  # nur localhost (G5)
    web_port: int = 8765
    public_url: str = ""

    # --- Sonstiges -------------------------------------------------------------
    log_level: str = "INFO"
    extra: dict[str, str] = field(default_factory=dict)

    # ---------------------------------------------------------------- utils
    def __post_init__(self) -> None:
        if not (0 <= self.default_volume <= 300):
            raise ConfigError("DEFAULT_VOLUME muss zwischen 0 und 300 liegen")
        if not (0 <= self.crossfade_seconds <= 20):
            raise ConfigError("CROSSFADE_SECONDS muss zwischen 0 und 20 liegen")
        if not (0 <= self.fade_in_seconds <= 20):
            raise ConfigError("FADE_IN_SECONDS muss zwischen 0 und 20 liegen")
        for source in self.source_order:
            if source not in ("jf", "yt"):
                raise ConfigError(f"SOURCE_ORDER darf nur jf/yt enthalten, ist {self.source_order!r}")

    @property
    def db_path(self) -> str:
        return os.path.join(self.data_dir, "djqwen.sqlite3")

    @property
    def tmp_dir(self) -> str:
        """Nur für die gerade laufende Wiedergabe; wird nach jedem Titel geleert."""
        return os.path.join(self.cache_dir, "tmp")

    def ensure_dirs(self) -> None:
        for path in (self.data_dir, self.cache_dir, self.log_dir, self.tmp_dir):
            os.makedirs(path, exist_ok=True)

    def has_jellyfin(self) -> bool:
        return bool(self.jellyfin_url and self.jellyfin_api_key)

    @property
    def jellyfin_available(self) -> bool:
        """Konfiguriert? (Ob der Server erreichbar ist, prueft JellyfinClient.available.)"""
        return self.has_jellyfin()

    def resolved_video_format(self) -> str:
        if self.video_format:
            return self.video_format
        h = self.video_height
        return (
            f"bestvideo[height<={h}][ext=mp4]+bestaudio[ext=m4a]"
            f"/bestvideo[height<={h}]+bestaudio"
            f"/best[height<={h}]/best"
        )

    # ---------------------------------------------------------------- load
    @classmethod
    def load(cls) -> "Config":
        """Konfiguration aus Umgebungsvariablen (Alias fuer from_env)."""
        return cls.from_env()

    @classmethod
    def from_env(cls) -> "Config":
        return cls(
            data_dir=_str("DJQWEN_DATA_DIR", _home("Library", "Application Support", "DjQwen")),
            cache_dir=_str("DJQWEN_CACHE_DIR", _home("Library", "Caches", "DjQwen")),
            log_dir=_str("DJQWEN_LOG_DIR", _home("Library", "Logs", "DjQwen")),
            cache_max_mb=_int("CACHE_MAX_MB", 20_480),
            jellyfin_url=_str("JELLYFIN_URL").rstrip("/"),
            jellyfin_api_key=_str("JELLYFIN_API_KEY"),
            jellyfin_libraries=_list("JELLYFIN_LIBRARIES"),
            jellyfin_prefer_direct=_bool("JELLYFIN_PREFER_DIRECT", True),
            jellyfin_report_play=_bool("JELLYFIN_REPORT_PLAY", True),
            jellyfin_timeout=_float("JELLYFIN_TIMEOUT", 10.0),
            source_order=_list("SOURCE_ORDER", ("jf", "yt")),
            llm_profiles_json=_str("LLM_PROFILES_JSON"),
            llm_timeout=_float("LLM_TIMEOUT", 20.0),
            llm_fallback_templates=_bool("LLM_FALLBACK_TEMPLATES", True),
            audio_device=_str("AUDIO_DEVICE"),
            default_volume=_int("DEFAULT_VOLUME", 60),
            crossfade_seconds=_float("CROSSFADE_SECONDS", 6.0),
            fade_in_seconds=_float("FADE_IN_SECONDS", 0.0),
            enable_video=_bool("ENABLE_VIDEO", True),
            video_height=_int("VIDEO_HEIGHT", 480),
            video_fps=_float("VIDEO_FPS", 24.0),
            video_bitrate=_int("VIDEO_BITRATE", 600_000),
            baer_enabled=_bool("BAER_ENABLED", True),
            baer_over_video=_bool("BAER_OVER_VIDEO", True),
            baer_assets=_str("BAER_ASSETS"),
            ansage_enabled=_bool("ANSAGE_ENABLED", True),
            ansage_voice=_str("ANSAGE_VOICE", _DEFAULT_PIPER_VOICE),
            piper_bin=_str("PIPER_BIN", _DEFAULT_PIPER_BIN),
            moderation_enabled=_bool("MODERATION_ENABLED", True),
            moderation_tz=_str("MODERATION_TZ", "Europe/Berlin"),
            dj_name=_str("DJ_NAME", "DjQwen"),
            dj_name_spoken=_str("DJ_NAME_SPOKEN", "DJ Kwen"),
            zuruf_enabled=_bool("ZURUF_ENABLED", False),
            zuruf_every=_float("ZURUF_EVERY", 75.0),
            yt_player_client=_str("YTDLP_PLAYER_CLIENT"),
            yt_cookies_file=_str("YTDLP_COOKIES_FILE"),
            audio_format=_str("YTDLP_FORMAT_AUDIO", "bestaudio/best"),
            video_format=_str("YTDLP_FORMAT_VIDEO"),
            max_song_seconds=_int("MAX_SONG_SECONDS", 600),
            web_enabled=_bool("WEB_ENABLED", True),
            web_host=_str("WEB_HOST", "127.0.0.1"),
            web_port=_int("WEB_PORT", 8765),
            public_url=_str("PUBLIC_URL").rstrip("/"),
            log_level=_str("LOG_LEVEL", "INFO"),
        )
