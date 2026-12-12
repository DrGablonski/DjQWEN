"""Config: TOML + Env-Vorrang, Laufzeit-Settings, Secrets nie sichtbar."""

from __future__ import annotations

from djqwen.config import Config, default_config_path


def _write(tmp_path, text):
    p = tmp_path / "config.toml"
    p.write_text(text, encoding="utf-8")
    return p


def test_toml_und_env_vorrang(tmp_path):
    p = _write(tmp_path, """
[server]
port = 9000
[jellyfin]
url = "http://toml:8096"
api_key = "toml-key"
libraries = ["Musik"]
[audio]
crossfade_seconds = 4.5
[[llm.profiles]]
name = "lokal"
base_url = "http://127.0.0.1:11434/v1"
model = "qwen"
api_key = "geheim-profil"
""")
    env = {"DJQWEN_PORT": "8123", "DJQWEN_JELLYFIN_URL": "http://env:8096",
           "DJQWEN_LLM_BASE_URL": "http://llm/v1", "DJQWEN_LLM_MODEL": "m",
           "DJQWEN_LLM_API_KEY": "sk-geheim", "DJQWEN_DATA_DIR": str(tmp_path / "d"),
           "DJQWEN_CACHE_DIR": str(tmp_path / "c"), "DJQWEN_LOG_DIR": str(tmp_path / "l")}
    cfg = Config.load(p, env)
    assert cfg.port == 8123                       # Env schlaegt TOML
    assert cfg.jellyfin_url == "http://env:8096"
    assert cfg.jellyfin_api_key == "toml-key"     # nur TOML gesetzt
    assert cfg.jellyfin_libraries == ("Musik",)
    assert cfg.crossfade_seconds == 4.5
    assert cfg.data_dir == str(tmp_path / "d")
    profiles = cfg.llm_profiles_list()
    assert [p.name for p in profiles] == ["default", "lokal"]
    assert profiles[0].api_key == "sk-geheim"
    # Settings der Pakete
    assert cfg.engine_settings().crossfade == 4.5
    js = cfg.jellyfin_settings()
    assert js.configured and js.url == "http://env:8096"
    assert cfg.cache_settings().directory.startswith(str(tmp_path / "c"))


def test_secrets_nie_sichtbar(tmp_path):
    env = {"DJQWEN_TOKEN": "tok-123", "DJQWEN_JELLYFIN_API_KEY": "jf-456",
           "DJQWEN_LLM_API_KEY": "sk-789", "DJQWEN_DATA_DIR": str(tmp_path)}
    cfg = Config.load(tmp_path / "fehlt.toml", env)
    cfg.llm_profiles = [{"name": "x", "api_key": "sk-profil"}]
    text = repr(cfg) + str(cfg.public_dict())
    for secret in ("tok-123", "jf-456", "sk-789", "sk-profil"):
        assert secret not in text


def test_kaputte_werte_und_toml(tmp_path, caplog):
    p = _write(tmp_path, "das ist [kein toml")
    cfg = Config.load(p, {"DJQWEN_PORT": "abc", "DJQWEN_DATA_DIR": str(tmp_path)})
    assert cfg.port == 8765                       # Default bleibt
    assert "unlesbar" in caplog.text


def test_laufzeit_settings(tmp_path):
    cfg = Config.load(tmp_path / "x.toml", {"DJQWEN_DATA_DIR": str(tmp_path)})
    cfg.apply_runtime({"moderation_enabled": False, "crossfade_seconds": 3,
                       "cache_limit_bytes": "1000", "fremd": 1})
    assert cfg.runtime_dict() == {"moderation_enabled": False, "moderation_style": "normal", "moderation_every": 1,
                                  "crossfade_seconds": 3.0, "cache_limit_bytes": 1000}


def test_config_pfad(monkeypatch, tmp_path):
    assert default_config_path({"DJQWEN_CONFIG": str(tmp_path / "a.toml")}) == tmp_path / "a.toml"
    monkeypatch.setattr("djqwen.config._is_mac", lambda: False)
    assert default_config_path({"XDG_CONFIG_HOME": str(tmp_path)}) == \
        tmp_path / "djqwen" / "config.toml"


def test_app_entfernt_alte_profile_und_erlaubt_komma_im_pfad():
    cfg = Config(jellyfin_url="http://alt", jellyfin_api_key="alt", llm_model="alt",
                 llm_api_key="alt", llm_profiles=[{"name": "alt"}])
    cfg.apply_env({"DJQWEN_APP_JELLYFIN": "1", "DJQWEN_APP_LLM": "1",
                   "DJQWEN_MUSIC_FOLDER": "/Jazz, Soul", "DJQWEN_JELLYFIN_URL": "http://neu"})
    assert not cfg.has_jellyfin and not cfg.jellyfin_api_key
    assert not cfg.llm_profiles_list() and not cfg.llm_api_key
    assert cfg.file_roots == ("/Jazz, Soul",)
