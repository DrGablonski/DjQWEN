"""Konfiguration des Kerns (WP5): TOML-Datei + Umgebungsvariablen -> Settings aller Pakete.

Rangfolge (hoeher gewinnt):

1. Laufzeit-Einstellungen aus der DB-Tabelle ``settings`` (nur die vier Schluessel aus
   ``RUNTIME_KEYS`` – die App aendert sie per ``PATCH /settings``),
2. Umgebungsvariablen ``DJQWEN_*`` (die App ist Quelle der Wahrheit fuer URLs/Keys),
3. ``config.toml``,
4. Defaults dieser Datei bzw. der Settings-Dataclasses der Pakete.

Ort der TOML-Datei: ``$DJQWEN_CONFIG`` oder
``~/Library/Application Support/DjQwen/config.toml`` (macOS) bzw.
``$XDG_CONFIG_HOME/djqwen/config.toml`` (sonst).

Secrets (``token``, ``jellyfin_api_key``, ``llm_api_key``, ``llm.profiles[].api_key``) erscheinen
nie in ``repr``/``public_dict``/Logs.
"""

from __future__ import annotations

import logging
import os
import sys
import tomllib
from dataclasses import dataclass, field, fields
from pathlib import Path
from typing import Any, Mapping

log = logging.getLogger(__name__)

SECRET_FIELDS = frozenset({"token", "jellyfin_api_key", "llm_api_key"})

# Laufzeit-Einstellungen: nicht geheim, per API aenderbar, in der DB.
RUNTIME_KEYS: dict[str, type] = {
    "moderation_enabled": bool,
    "moderation_every": int,
    "moderation_style": str,
    "crossfade_seconds": float,
    "cache_limit_bytes": int,
}

GIB = 1024 ** 3


# --------------------------------------------------------------------------- Pfade
def _is_mac() -> bool:
    return sys.platform == "darwin"


def _home(*parts: str) -> Path:
    return Path(os.path.expanduser("~")).joinpath(*parts)


def default_config_path(env: Mapping[str, str] | None = None) -> Path:
    env = os.environ if env is None else env
    if env.get("DJQWEN_CONFIG"):
        return Path(env["DJQWEN_CONFIG"]).expanduser()
    if _is_mac():
        return _home("Library", "Application Support", "DjQwen", "config.toml")
    base = env.get("XDG_CONFIG_HOME") or str(_home(".config"))
    return Path(base) / "djqwen" / "config.toml"


def _default_data_dir(env: Mapping[str, str]) -> Path:
    if _is_mac():
        return _home("Library", "Application Support", "DjQwen")
    base = env.get("XDG_DATA_HOME") or str(_home(".local", "share"))
    return Path(base) / "djqwen"


def _default_cache_dir(env: Mapping[str, str]) -> Path:
    if _is_mac():
        return _home("Library", "Caches", "DjQwen")
    base = env.get("XDG_CACHE_HOME") or str(_home(".cache"))
    return Path(base) / "djqwen"


def _default_log_dir(env: Mapping[str, str]) -> Path:
    if _is_mac():
        return _home("Library", "Logs", "DjQwen")
    base = env.get("XDG_STATE_HOME") or str(_home(".local", "state"))
    return Path(base) / "djqwen" / "logs"


def _default_voice() -> str:
    """Piper-Stimme wie im Legacy-Kern (``tts``-Befehl dieses Rechners), falls vorhanden."""
    for cand in (_home(".local", "share", "piper-voices", "de_DE-thorsten-medium.onnx"),
                 _home("Library", "Application Support", "DjQwen", "voices",
                       "de_DE-thorsten-medium.onnx")):
        if cand.exists():
            return str(cand)
    return ""


# --------------------------------------------------------------------------- Config
@dataclass
class Config:
    # Server
    host: str = "127.0.0.1"
    port: int = 8765
    token: str = ""
    allowed_origins: tuple[str, ...] = ()     # Browser-Origins sind sonst verboten
    # Pfade (leer = Plattform-Default, siehe resolve_paths)
    data_dir: str = ""
    cache_dir: str = ""
    log_dir: str = ""
    config_path: str = ""
    # Audio
    audio_device: str = ""                    # leer = Standardgeraet
    volume: float = 100.0
    crossfade_seconds: float = 6.0
    target_lufs: float = -14.0
    normalize: bool = True
    # Jellyfin
    jellyfin_url: str = ""
    jellyfin_api_key: str = ""
    jellyfin_libraries: tuple[str, ...] = ()
    jellyfin_report_play: bool = True
    # YouTube
    youtube_enabled: bool = True
    youtube_cookies_file: str = ""
    youtube_player_client: str = ""
    youtube_max_song_seconds: int = 600
    # Lokale Dateien
    file_roots: tuple[str, ...] = ()
    # Cache
    cache_limit_bytes: int = 20 * GIB
    # LLM
    llm_base_url: str = ""
    llm_model: str = ""
    llm_api_key: str = ""
    llm_persona: str = ""
    llm_timeout: float = 12.0
    llm_profiles: list[dict[str, Any]] = field(default_factory=list)   # [[llm.profiles]]
    # Stimme
    piper_voice: str = ""
    piper_bin: str = "piper"
    # DJ
    moderation_enabled: bool = True
    moderation_every: int = 1
    moderation_style: str = "normal"
    dj_name: str = "DJ Kwen"
    timezone: str = "Europe/Berlin"
    # Kern-Takte
    health_interval: float = 15.0
    llm_health_interval: float = 300.0
    beat_hz: float = 8.0

    # ------------------------------------------------------------ Laden
    @classmethod
    def load(cls, path: str | Path | None = None,
             env: Mapping[str, str] | None = None) -> "Config":
        """TOML (falls vorhanden) + Env. Defekte TOML -> Warnung, Defaults (nie Absturz)."""
        env = os.environ if env is None else env
        cfg_path = Path(path) if path else default_config_path(env)
        data: dict[str, Any] = {}
        if cfg_path.is_file():
            try:
                with open(cfg_path, "rb") as fh:
                    data = tomllib.load(fh)
            except (OSError, tomllib.TOMLDecodeError) as exc:
                log.warning("Konfiguration %s unlesbar (%s) – nutze Defaults", cfg_path, exc)
        cfg = cls.from_toml(data)
        cfg.config_path = str(cfg_path)
        cfg.apply_env(env)
        cfg.resolve_paths(env)
        return cfg

    @classmethod
    def from_toml(cls, data: Mapping[str, Any]) -> "Config":
        cfg = cls()
        for (section, key), attr in _TOML_MAP.items():
            sect = data.get(section) if section else data
            if isinstance(sect, Mapping) and key in sect:
                cfg._set(attr, sect[key], source=f"{section}.{key}")
        llm = data.get("llm")
        if isinstance(llm, Mapping) and isinstance(llm.get("profiles"), list):
            cfg.llm_profiles = [dict(p) for p in llm["profiles"] if isinstance(p, Mapping)]
        return cfg

    def apply_env(self, env: Mapping[str, str]) -> None:
        # Explizit in der App verwaltete Profile duerfen keine alten TOML-Schluessel erben.
        if env.get("DJQWEN_APP_JELLYFIN") == "1":
            self.jellyfin_url = self.jellyfin_api_key = ""
        if env.get("DJQWEN_APP_LLM") == "1":
            self.llm_base_url = self.llm_model = self.llm_api_key = ""
            self.llm_profiles = []
        for name, attr in _ENV_MAP.items():
            raw = env.get(name)
            if raw is not None and raw.strip() != "":
                self._set(attr, raw.strip(), source=name)

        if "DJQWEN_MUSIC_FOLDER" in env:
            folder = env["DJQWEN_MUSIC_FOLDER"]
            self.file_roots = (folder,) if folder else ()

    def resolve_paths(self, env: Mapping[str, str]) -> None:
        self.data_dir = str(Path(self.data_dir).expanduser()) if self.data_dir \
            else str(_default_data_dir(env))
        self.cache_dir = str(Path(self.cache_dir).expanduser()) if self.cache_dir \
            else str(_default_cache_dir(env))
        self.log_dir = str(Path(self.log_dir).expanduser()) if self.log_dir \
            else str(_default_log_dir(env))
        if not self.piper_voice:
            self.piper_voice = _default_voice()

    def _set(self, attr: str, value: Any, *, source: str) -> None:
        kind = _TYPES[attr]
        try:
            setattr(self, attr, _coerce(value, kind))
        except (TypeError, ValueError):
            shown = "***" if attr in SECRET_FIELDS else repr(value)
            log.warning("Ungueltiger Wert fuer %s: %s – ignoriert", source, shown)

    # ------------------------------------------------------------ Laufzeit-Settings
    def apply_runtime(self, stored: Mapping[str, Any]) -> None:
        """Werte aus der DB-Settings-Tabelle uebernehmen (nur RUNTIME_KEYS)."""
        for key, kind in RUNTIME_KEYS.items():
            if key in stored:
                try:
                    setattr(self, key, _coerce(stored[key], kind))
                except (TypeError, ValueError):
                    log.warning("Gespeicherte Einstellung %s ungueltig – ignoriert", key)

    def runtime_dict(self) -> dict[str, Any]:
        return {k: getattr(self, k) for k in RUNTIME_KEYS}

    # ------------------------------------------------------------ Ableitungen
    @property
    def db_path(self) -> str:
        return str(Path(self.data_dir) / "library.db")

    @property
    def audio_cache_dir(self) -> str:
        return str(Path(self.cache_dir) / "audio")

    @property
    def artwork_dir(self) -> str:
        return str(Path(self.cache_dir) / "artwork")

    @property
    def tmp_dir(self) -> str:
        return str(Path(self.cache_dir) / "tmp")

    @property
    def has_jellyfin(self) -> bool:
        return bool(self.jellyfin_url and self.jellyfin_api_key)

    def ensure_dirs(self) -> None:
        for d in (self.data_dir, self.cache_dir, self.log_dir, self.audio_cache_dir,
                  self.artwork_dir, self.tmp_dir):
            os.makedirs(d, exist_ok=True)

    def public_dict(self) -> dict[str, Any]:
        """Alles ausser Secrets (fuer Diagnose/Logs). Secrets nur als gesetzt/leer."""
        out: dict[str, Any] = {}
        for f in fields(self):
            val = getattr(self, f.name)
            if f.name in SECRET_FIELDS:
                out[f.name] = "gesetzt" if val else ""
            elif f.name == "llm_profiles":
                out[f.name] = [{k: ("gesetzt" if k == "api_key" and v else v)
                                for k, v in p.items()} for p in val]
            else:
                out[f.name] = list(val) if isinstance(val, tuple) else val
        return out

    def __repr__(self) -> str:
        inner = ", ".join(f"{k}={v!r}" for k, v in self.public_dict().items())
        return f"Config({inner})"

    # ------------------------------------------------------------ Settings der Pakete
    def engine_settings(self):
        from djqwen.audio.engine import EngineSettings
        return EngineSettings(crossfade=max(0.0, self.crossfade_seconds),
                              target_lufs=self.target_lufs, normalize=self.normalize,
                              volume=self.volume)

    def controller_settings(self):
        from djqwen.playback.controller import ControllerSettings
        return ControllerSettings()

    def jellyfin_settings(self):
        from djqwen.sources.jellyfin import JellyfinSettings
        return JellyfinSettings(url=self.jellyfin_url, api_key=self.jellyfin_api_key,
                                libraries=tuple(self.jellyfin_libraries),
                                report_play=self.jellyfin_report_play)

    def youtube_settings(self):
        from djqwen.sources.youtube import YouTubeSettings
        return YouTubeSettings(cookies_file=self.youtube_cookies_file,
                               player_client=self.youtube_player_client,
                               max_song_seconds=self.youtube_max_song_seconds)

    def file_settings(self):
        from djqwen.sources.files import FileSourceSettings
        return FileSourceSettings(roots=tuple(os.path.expanduser(r) for r in self.file_roots),
                                  extra_allowed=(self.audio_cache_dir,))

    def resolver_settings(self):
        from djqwen.sources.resolver import ResolverSettings
        return ResolverSettings()

    def cache_settings(self):
        from djqwen.library.cache import CacheSettings
        return CacheSettings(directory=self.audio_cache_dir,
                             max_bytes=max(0, self.cache_limit_bytes))

    def llm_profiles_list(self):
        """Profile: Env-/Top-Level-Profil zuerst (Env hat Vorrang), dann ``[[llm.profiles]]``."""
        from djqwen.dj.llm import LlmProfile
        out: list[LlmProfile] = []
        if self.llm_base_url and self.llm_model:
            out.append(LlmProfile(name="default", base_url=self.llm_base_url,
                                  model=self.llm_model, api_key=self.llm_api_key,
                                  persona=self.llm_persona))
        for i, p in enumerate(self.llm_profiles):
            try:
                out.append(LlmProfile(
                    name=str(p.get("name") or f"profil{i + 1}"),
                    base_url=str(p.get("base_url") or ""), model=str(p.get("model") or ""),
                    api_key=str(p.get("api_key") or ""),
                    persona=str(p.get("persona") or self.llm_persona),
                    temperature=float(p.get("temperature", 0.7)),
                    enabled=bool(p.get("enabled", True))))
            except (TypeError, ValueError):
                log.warning("LLM-Profil %d ungueltig – ignoriert", i + 1)
        return out

    def llm_settings(self):
        from djqwen.dj.llm import LlmSettings
        return LlmSettings(timeout_s=self.llm_timeout)

    def tts_settings(self):
        from djqwen.dj.tts import TtsSettings
        return TtsSettings(voice_path=self.piper_voice, piper_bin=self.piper_bin)

    def moderator_settings(self):
        from djqwen.dj.moderator import ModeratorSettings
        return ModeratorSettings(style=self.moderation_style, every_n_transitions=max(1, self.moderation_every),
                                 dj_name=self.dj_name, timezone=self.timezone)

    def radio_settings(self):
        from djqwen.dj.radio import RadioSettings
        return RadioSettings()

    def assistant_settings(self):
        from djqwen.dj.assistant import AssistantSettings
        return AssistantSettings()


# --------------------------------------------------------------------------- Abbildungen
_TYPES: dict[str, Any] = {f.name: f.type for f in fields(Config)}

# (TOML-Abschnitt, Schluessel) -> Attribut
_TOML_MAP: dict[tuple[str, str], str] = {
    ("server", "host"): "host", ("server", "port"): "port", ("server", "token"): "token",
    ("server", "allowed_origins"): "allowed_origins",
    ("paths", "data_dir"): "data_dir", ("paths", "cache_dir"): "cache_dir",
    ("paths", "log_dir"): "log_dir",
    ("audio", "device"): "audio_device", ("audio", "volume"): "volume",
    ("audio", "crossfade_seconds"): "crossfade_seconds", ("audio", "target_lufs"): "target_lufs",
    ("audio", "normalize"): "normalize",
    ("jellyfin", "url"): "jellyfin_url", ("jellyfin", "api_key"): "jellyfin_api_key",
    ("jellyfin", "libraries"): "jellyfin_libraries",
    ("jellyfin", "report_play"): "jellyfin_report_play",
    ("youtube", "enabled"): "youtube_enabled", ("youtube", "cookies_file"): "youtube_cookies_file",
    ("youtube", "player_client"): "youtube_player_client",
    ("youtube", "max_song_seconds"): "youtube_max_song_seconds",
    ("files", "roots"): "file_roots",
    ("cache", "limit_bytes"): "cache_limit_bytes",
    ("llm", "base_url"): "llm_base_url", ("llm", "model"): "llm_model",
    ("llm", "api_key"): "llm_api_key", ("llm", "persona"): "llm_persona",
    ("llm", "timeout"): "llm_timeout",
    ("tts", "voice"): "piper_voice", ("tts", "piper_bin"): "piper_bin",
    ("dj", "moderation_style"): "moderation_style",
    ("dj", "moderation_enabled"): "moderation_enabled",
    ("dj", "moderation_every"): "moderation_every", ("dj", "name"): "dj_name",
    ("dj", "timezone"): "timezone",
    ("core", "health_interval"): "health_interval",
    ("core", "llm_health_interval"): "llm_health_interval", ("core", "beat_hz"): "beat_hz",
}

_ENV_MAP: dict[str, str] = {
    "DJQWEN_HOST": "host", "DJQWEN_PORT": "port", "DJQWEN_TOKEN": "token",
    "DJQWEN_ALLOWED_ORIGINS": "allowed_origins",
    "DJQWEN_DATA_DIR": "data_dir", "DJQWEN_CACHE_DIR": "cache_dir", "DJQWEN_LOG_DIR": "log_dir",
    "DJQWEN_AUDIO_DEVICE": "audio_device",
    "DJQWEN_JELLYFIN_URL": "jellyfin_url", "DJQWEN_JELLYFIN_API_KEY": "jellyfin_api_key",
    "DJQWEN_JELLYFIN_LIBRARIES": "jellyfin_libraries",
    "DJQWEN_YOUTUBE_COOKIES": "youtube_cookies_file",
    "DJQWEN_FILE_ROOTS": "file_roots",
    "DJQWEN_LLM_BASE_URL": "llm_base_url", "DJQWEN_LLM_MODEL": "llm_model",
    "DJQWEN_LLM_API_KEY": "llm_api_key",
    "DJQWEN_PIPER_VOICE": "piper_voice", "DJQWEN_PIPER_BIN": "piper_bin",
}


def _coerce(value: Any, kind: Any) -> Any:
    kind = kind.__name__ if isinstance(kind, type) else str(kind)
    if kind == "bool":
        if isinstance(value, bool):
            return value
        if isinstance(value, (int, float)):
            return bool(value)
        text = str(value).strip().lower()
        if text in ("1", "true", "yes", "ja", "on"):
            return True
        if text in ("0", "false", "no", "nein", "off"):
            return False
        raise ValueError(value)
    if kind == "int":
        if isinstance(value, bool):
            raise TypeError(value)
        return int(float(value)) if isinstance(value, (int, float)) else int(str(value).strip())
    if kind == "float":
        if isinstance(value, bool):
            raise TypeError(value)
        return float(value)
    if kind == "str":
        if isinstance(value, (dict, list)):
            raise TypeError(value)
        return str(value)
    if kind.startswith("tuple"):
        if isinstance(value, str):
            parts = [p.strip() for p in value.split(",")]      # Env: kommagetrennt
            return tuple(p for p in parts if p)
        if isinstance(value, (list, tuple)):
            return tuple(str(v) for v in value)
        raise TypeError(value)
    return value
