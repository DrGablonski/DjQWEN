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


async def _serve(cfg, *, no_audio: bool = False, port: int | None = None) -> None:
    """Daemon: Kern starten, API/Dashboard ausliefern, bis Strg-C kommt."""
    from . import api
    from .core import Core

    core = Core(cfg)
    await core.start(skip_audio=no_audio)
    runner = await api.serve(core, port=port or cfg.web_port)
    print(f"DjQwen läuft: http://127.0.0.1:{port or cfg.web_port} "
          f"(Audio: {'aus' if no_audio else 'an'})")
    td = os.environ.get("DQ_TASKDUMP")  # DQ_TASKDUMP=n: asyncio-Task-Stacks alle n s ins Log
    if td:
        async def _taskdump() -> None:
            import io
            while True:
                await asyncio.sleep(float(td))
                tasks = asyncio.all_tasks()
                logging.getLogger("djqwen.taskdump").info("Task-Dump: %d Tasks", len(tasks))
                for t in tasks:
                    buf = io.StringIO()
                    t.print_stack(file=buf)
                    lines = buf.getvalue().strip().replace("\n", " | ")
                    logging.getLogger("djqwen.taskdump").info(">> %s", lines[:600])
        asyncio.get_running_loop().create_task(_taskdump())
    try:
        await asyncio.Event().wait()  # bis SIGINT
    finally:
        await runner.cleanup()
        await core.stop()


async def _play(cfg, query: str, *, no_audio: bool = False) -> None:
    """Einmal Musik abspielen (CLI), ende wenn der Titel durch ist."""
    from .core import Core

    core = Core(cfg)
    await core.start(skip_audio=no_audio)
    done: asyncio.Future = asyncio.get_running_loop().create_future()

    async def on_event(typ: str, data: dict) -> None:
        if typ in ("track-end", "queue-empty", "missing") and not done.done():
            done.set_result(typ)

    core.add_listener(on_event)
    try:
        track = await core.play_query(query)
        print(f"Spiele: {track.title} ({track.key})")
        await done  # bis das Stueck durch ist
    finally:
        await core.stop()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="djqwen", description="DjQwen – KI-DJ auf dem Mac")
    parser.add_argument("--diag", action="store_true", help="Diagnose ausfuehren und beenden")
    sub = parser.add_subparsers(dest="command")
    p_play = sub.add_parser("play", help="Titel suchen und abspielen (M1)")
    p_play.add_argument("query", nargs="+")
    p_play.add_argument("--no-audio", action="store_true", help="ohne Soundkarte testen")
    p_serve = sub.add_parser("serve", help="Daemon mit Dashboard starten (M1)")
    p_serve.add_argument("--no-audio", action="store_true", help="ohne Soundkarte testen")
    p_serve.add_argument("--port", type=int, default=None, help="API-Port (Standard: Konfiguration)")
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
        # Log auf stderr: die Mac-App leitet stderr in ihre Logdatei um ("Log oeffnen").
        logging.basicConfig(
            level=getattr(logging, cfg.log_level.upper(), logging.INFO),
            stream=sys.stderr,
            format="%(asctime)s %(levelname)-7s %(name)s: %(message)s",
        )
        import faulthandler  # DQ_FAULTHANDLER=n: nativer Thread-Dump alle n s (Haenge-Falle)
        fh = os.environ.get("DQ_FAULTHANDLER")
        if fh:
            faulthandler.enable()
            faulthandler.dump_traceback_later(float(fh), repeat=True)
        try:
            if args.command == "serve":
                asyncio.run(_serve(cfg, no_audio=args.no_audio, port=args.port))
            else:
                asyncio.run(_play(cfg, " ".join(args.query), no_audio=args.no_audio))
        except KeyboardInterrupt:
            pass
        return 0

    parser.print_help()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
