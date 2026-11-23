"""DjQwen – Einstiegspunkt.

    djqwen --diag          Diagnose (M0): Abhaengigkeiten, Stimmdaten, Konfiguration
    djqwen play "titel"    abspielen (M1)
    djqwen serve           Daemon mit lokalem Dashboard laufen lassen (M1)
"""

from __future__ import annotations

import argparse
import asyncio
import importlib
import logging
import os
import shutil
import sys


def _line(label: str, good: bool, info: str = "") -> bool:
    print(f"[{'OK ' if good else 'FEHL'}] {label}" + (f": {info}" if info else ""))
    return good


def diagnose() -> bool:
    """Diagnose wie das fruehere --check aus MusikBotMatrix, ohne Matrix naturlich."""
    from .config import Config

    ok = True
    cfg = Config.from_env()
    print(f"DjQwen-Diagnose – Daten: {cfg.data_dir}")

    for module, feature in (
        ("av", "Audio-/Videodekodierung (player)"),
        ("numpy", "Mix-Loop"),
        ("yt_dlp", "YouTube-Downloads"),
        ("aiohttp", "Dashboard/Client"),
        ("sounddevice", "Lokale Audioausgabe"),
        ("PIL", "Cover/Baer-Bilder"),
    ):
        try:
            mod = importlib.import_module(module)
            version = getattr(mod, "__version__", "")
            ok &= _line(module, True, f"{feature}{' ' + version if version else ''}")
        except Exception as exc:  # noqa: BLE001 - Diagnose soll alles zeigen
            ok = _line(module, False, f"{feature} – {exc}") and ok

    # Piper-Stimme (D4): erst die konfigutierte, dann die `tts`-Stimme dieses Rechners.
    voice = cfg.ansage_voice
    if not os.path.exists(voice):
        ok &= _line("piper-voice", False, f"nicht gefunden: {voice} (ANSAGE_VOICE setzen)")
    else:
        ok &= _line("piper-voice", True, voice)
    piper = shutil.which(cfg.piper_bin) or (cfg.piper_bin if os.path.exists(cfg.piper_bin) else None)
    if piper:
        ok &= _line("piper", True, piper)
    else:
        try:
            importlib.import_module("piper")
            ok &= _line("piper", True, "piper-tts (Python)")
        except Exception:
            ok = _line("piper", False, "weder Piper-Binaerdatei noch piper-tts gefunden") and ok

    # Konfiguration / optionale Dienste
    ok &= _line("jellyfin", cfg.has_jellyfin(), cfg.jellyfin_url or "JELLYFIN_URL + JELLYFIN_API_KEY fehlen (M2)")
    if cfg.llm_profiles_json:
        import json

        try:
            profiles = json.loads(cfg.llm_profiles_json)
            ok &= _line("llm", isinstance(profiles, list) and bool(profiles), f"{len(profiles)} Profil(e)")
        except Exception as exc:
            ok = _line("llm", False, f"LLM_PROFILES_JSON ungueltig: {exc}") and ok
    else:
        print("[HINW] llm: keine Profile (LLM_PROFILES_JSON) – M3, bis dahin Template-Moderation")

    try:
        cfg.ensure_dirs()
        ok &= _line("verzeichnis", True, cfg.data_dir)
        from .store import TrackStore

        store = TrackStore(cfg.db_path, cfg.tmp_dir)
        store.close()
        ok &= _line("datenbank", True, cfg.db_path)
    except Exception as exc:
        ok = _line("datenbank", False, str(exc)) and ok
    return ok


async def _serve(cfg) -> None:  # M1: Fullstack (Spieler + Dashboard + lokaler Ausgang)
    raise SystemExit("Noch nicht umgesetzt (M1): Wiedergabe-Daemon.")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="djqwen", description="DjQwen – KI-DJ auf dem Mac")
    parser.add_argument("--diag", action="store_true", help="Diagnose ausfuehren und beenden")
    sub = parser.add_subparsers(dest="command")
    p_play = sub.add_parser("play", help="Titel suchen und abspielen (M1)")
    p_play.add_argument("query", nargs="+")
    sub.add_parser("serve", help="Daemon mit Dashboard starten (M1)")
    args = parser.parse_args(argv)

    if args.diag:
        return 0 if diagnose() else 1

    if args.command in ("play", "serve"):
        from .config import Config, ConfigError

        try:
            cfg = Config.from_env()
        except ConfigError as exc:
            print(f"Konfiguration: {exc}", file=sys.stderr)
            return 1
        try:
            asyncio.run(_serve(cfg))
        except SystemExit as exc:
            print(exc.code)
            return 0 if str(exc.code).startswith("Noch nicht") else 1
        return 0

    parser.print_help()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
