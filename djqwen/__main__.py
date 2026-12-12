"""DjQwen – Einstiegspunkt (``djqwen …`` bzw. ``python -m djqwen …``).

    djqwen serve [--port P] [--host 127.0.0.1] [--insecure] [--no-audio]
    djqwen play <suche>      Titel suchen und im Terminal abspielen (Test ohne App)
    djqwen diag              Diagnose: Abhaengigkeiten, Audio, Jellyfin, LLM, Piper, Pfade
    djqwen --diag            wie ``diag``
"""

from __future__ import annotations

import os

# Der Kern rechnet nur kleine Bloecke; ein BLAS-Threadpool pro Kern bringt nichts, verbrennt
# aber auf Rechnern mit vielen Kernen dauerhaft CPU (Spin-Wait). Vor dem numpy-Import setzen.
for _var in ("OPENBLAS_NUM_THREADS", "OMP_NUM_THREADS", "MKL_NUM_THREADS"):
    os.environ.setdefault(_var, "1")

import argparse
import asyncio
import importlib
import logging
import logging.handlers
import signal
import sys
from typing import Any

from .config import Config

log = logging.getLogger("djqwen")

LOG_FILE = "djqwen-core.log"     # core.log schreibt die Mac-App selbst (aus stderr)


# --------------------------------------------------------------------------- Logging
def setup_logging(cfg: Config, *, verbose: bool = False, to_file: bool = True) -> None:
    root = logging.getLogger()
    for h in list(root.handlers):
        root.removeHandler(h)
    from .redact import RedactingFormatter
    fmt = RedactingFormatter("%(asctime)s %(levelname)-7s %(name)s: %(message)s")
    err = logging.StreamHandler(sys.stderr)
    err.setFormatter(fmt)
    root.addHandler(err)
    if to_file:
        try:
            os.makedirs(cfg.log_dir, exist_ok=True)
            fh = logging.handlers.RotatingFileHandler(
                os.path.join(cfg.log_dir, LOG_FILE), maxBytes=5 * 1024 * 1024, backupCount=2,
                encoding="utf-8")
            fh.setFormatter(fmt)
            root.addHandler(fh)
        except OSError as exc:
            print(f"Logdatei nicht schreibbar ({exc}) – nur stderr", file=sys.stderr)
    root.setLevel(logging.DEBUG if verbose else logging.INFO)
    for noisy in ("aiohttp.access", "urllib3", "asyncio"):
        logging.getLogger(noisy).setLevel(logging.WARNING)


# --------------------------------------------------------------------------- serve
async def serve(cfg: Config, *, host: str, port: int, insecure: bool, no_audio: bool,
                ready: asyncio.Event | None = None,
                stop: asyncio.Event | None = None) -> None:
    from .api import run_server
    from .app import Core

    core = Core(cfg, no_audio=no_audio)
    stop = stop or asyncio.Event()
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGINT, signal.SIGTERM):
        try:
            loop.add_signal_handler(sig, stop.set)
        except (NotImplementedError, RuntimeError, ValueError):
            pass
    await core.start()
    runner = None
    try:
        runner = await run_server(core, host=host, port=port, token=cfg.token,
                                  insecure=insecure)
        log.info("DjQwen-API bereit: http://%s:%d (Auth: %s, Audio: %s)", host, port,
                 "Token" if cfg.token else "AUS (--insecure)", "aus" if no_audio else "an")
        if ready is not None:
            ready.set()
        await stop.wait()
        log.info("Beende …")
    finally:
        if runner is not None:
            await runner.cleanup()
        await core.stop()


def cmd_serve(args: argparse.Namespace) -> int:
    cfg = Config.load()
    setup_logging(cfg, verbose=args.verbose)
    port = args.port if args.port is not None else cfg.port
    host = args.host or cfg.host
    if not cfg.token and not args.insecure:
        log.error("DJQWEN_TOKEN fehlt – ohne Token nur mit --insecure starten (nur Tests!).")
        return 2
    if args.insecure and not cfg.token:
        log.warning("Unsicherer Modus: API ohne Token auf %s:%d", host, port)
    try:
        asyncio.run(serve(cfg, host=host, port=port, insecure=args.insecure,
                          no_audio=args.no_audio))
    except OSError as exc:
        log.error("Server startet nicht: %s", exc)
        return 1
    except KeyboardInterrupt:
        pass
    return 0


# --------------------------------------------------------------------------- play
async def play(cfg: Config, query: str, *, no_audio: bool) -> int:
    from .app import Core
    from .model import PlayState

    core = Core(cfg, no_audio=no_audio, persist_queue=False)   # Queue der App nicht anfassen
    await core.start()
    sub = core.bus.subscribe()
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGINT, signal.SIGTERM):
        try:
            loop.add_signal_handler(sig, stop.set)
        except (NotImplementedError, RuntimeError, ValueError):
            pass
    rc = 0
    try:
        item = await core.play(query=query, when="now")
        print(f"Spiele: {item.track.artist + ' – ' if item.track.artist else ''}"
              f"{item.track.title} ({item.track.ref})")
        started = False

        async def watch() -> None:
            nonlocal started, rc
            while True:
                ev = await sub.get()
                if ev.type == "track":
                    started = True
                elif ev.type == "error":
                    print(f"Fehler: {ev.data.get('message')}", file=sys.stderr)
                elif ev.type == "download" and ev.data.get("state") == "running":
                    print(f"\rDownload {ev.data.get('progress', 0) * 100:5.1f} %", end="",
                          file=sys.stderr)
                elif ev.type == "state" and ev.data.get("state") == PlayState.STOPPED.value:
                    if not started:
                        rc = 1
                    return

        watcher = asyncio.create_task(watch())
        waiter = asyncio.create_task(stop.wait())
        await asyncio.wait({watcher, waiter}, return_when=asyncio.FIRST_COMPLETED)
        for t in (watcher, waiter):
            t.cancel()
    except Exception as exc:  # noqa: BLE001
        print(f"Fehler: {exc}", file=sys.stderr)
        rc = 1
    finally:
        await core.stop()
    return rc


def cmd_play(args: argparse.Namespace) -> int:
    cfg = Config.load()
    setup_logging(cfg, verbose=args.verbose, to_file=False)
    try:
        return asyncio.run(play(cfg, " ".join(args.query), no_audio=args.no_audio))
    except KeyboardInterrupt:
        return 0


# --------------------------------------------------------------------------- diag
def _line(label: str, state: bool | None, info: str = "") -> None:
    tag = {True: "OK  ", False: "FEHL", None: "HINW"}[state]
    from .redact import redact
    print(f"[{tag}] {label}" + (f": {redact(info)}" if info else ""))


async def _diag_services(cfg: Config) -> dict[str, tuple[bool | None, str]]:
    out: dict[str, tuple[bool | None, str]] = {}
    if cfg.has_jellyfin:
        from .sources.jellyfin import JellyfinClient
        client = JellyfinClient(cfg.jellyfin_settings())
        try:
            info = await asyncio.wait_for(client.health(), 10)
            out["jellyfin"] = (True, f"{cfg.jellyfin_url} – {info.get('ServerName', '')} "
                                     f"{info.get('Version', '')}".strip())
        except Exception as exc:  # noqa: BLE001
            out["jellyfin"] = (False, f"{cfg.jellyfin_url}: {exc}")
        finally:
            await client.close()
    else:
        out["jellyfin"] = (None, "nicht konfiguriert (DJQWEN_JELLYFIN_URL + _API_KEY)")
    profiles = cfg.llm_profiles_list()
    if profiles:
        from .dj.llm import LlmClient
        llm = LlmClient(profiles, cfg.llm_settings())
        try:
            h = await asyncio.wait_for(llm.check(), cfg.llm_timeout + 5)
            out["llm"] = (h.ok, f"{profiles[0].name}: {profiles[0].model} – {h.detail}")
        except Exception as exc:  # noqa: BLE001
            out["llm"] = (False, str(exc) or "Zeitueberschreitung")
        finally:
            await llm.close()
    else:
        out["llm"] = (None, "kein Profil – Moderation ueber Templates, Chat ueber Regeln")
    return out


def diagnose(cfg: Config | None = None) -> bool:
    cfg = cfg or Config.load()
    from .app import youtube_health
    yt = youtube_health(cfg)
    ok = yt["ok"] is not False
    print(f"DjQwen-Diagnose (Python {sys.version.split()[0]})")
    _line("YouTube", yt["ok"], yt["detail"])
    for module, feature in (("av", "Dekodierung (PyAV/FFmpeg)"), ("numpy", "Mixer"),
                            ("aiohttp", "API/HTTP"), ("yt_dlp", "YouTube"),
                            ("sounddevice", "Audioausgabe (PortAudio)"), ("PIL", "Cover")):
        try:
            mod = importlib.import_module(module)
            ver = getattr(mod, "__version__", "") or getattr(mod, "version", "")
            if not isinstance(ver, str):
                ver = getattr(ver, "__version__", "")
            _line(module, True, f"{feature} {ver}".strip())
        except Exception as exc:  # noqa: BLE001
            ok = False
            _line(module, False, f"{feature} – {exc}")
    # Audio
    try:
        import sounddevice as sd
        dev = sd.query_devices(kind="output")
        _line("audio", True, f"{dev.get('name')} ({int(dev.get('default_samplerate', 0))} Hz)")
    except Exception as exc:  # noqa: BLE001
        _line("audio", False, f"kein Ausgabegeraet: {exc}")
        ok = False
    # Stimme
    from .dj.tts import PiperTts
    tts = PiperTts(cfg.tts_settings())
    if tts.available:
        _line("piper", True, cfg.piper_voice)
    elif cfg.piper_voice:
        _line("piper", False, f"Stimme {cfg.piper_voice} oder Piper-Programm fehlt")
    else:
        _line("piper", None, "keine Stimme (DJQWEN_PIPER_VOICE) – DJ bleibt stumm")
    # Dienste
    try:
        services = asyncio.run(_diag_services(cfg))
    except Exception as exc:  # noqa: BLE001
        services = {"dienste": (False, str(exc))}
    for name, (state, info) in services.items():
        _line(name, state, info)
        if state is False:
            ok = False
    # Pfade
    print(f"[INFO] Konfiguration: {cfg.config_path}"
          f"{'' if os.path.isfile(cfg.config_path) else ' (nicht vorhanden – Defaults)'}")
    try:
        cfg.ensure_dirs()
        from .library.db import Database
        Database(cfg.db_path).close()
        _line("daten", True, cfg.db_path)
        _line("cache", True, cfg.cache_dir)
        _line("logs", True, cfg.log_dir)
    except Exception as exc:  # noqa: BLE001
        ok = False
        _line("daten", False, str(exc))
    _line("token", True if cfg.token else None,
          "gesetzt" if cfg.token else "DJQWEN_TOKEN fehlt (serve braucht es oder --insecure)")
    return ok


def cmd_diag(args: argparse.Namespace) -> int:
    logging.basicConfig(level=logging.WARNING, stream=sys.stderr)
    return 0 if diagnose() else 1


# --------------------------------------------------------------------------- main
def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="djqwen", description="DjQwen – KI-DJ (Kern)")
    parser.add_argument("--diag", action="store_true", help="Diagnose ausfuehren und beenden")
    parser.add_argument("-v", "--verbose", action="store_true", help="Debug-Log")
    sub = parser.add_subparsers(dest="command")
    p = sub.add_parser("serve", help="API-Server fuer die Mac-App starten")
    p.add_argument("--port", type=int, default=None, help="Port (Standard: DJQWEN_PORT/8765)")
    p.add_argument("--host", default=None, help="Adresse (Standard: 127.0.0.1)")
    p.add_argument("--insecure", action="store_true", help="ohne DJQWEN_TOKEN erlauben (Tests)")
    p.add_argument("--no-audio", action="store_true", help="ohne Soundkarte (NullOutput)")
    p.add_argument("-v", "--verbose", action="store_true", default=argparse.SUPPRESS)
    p.set_defaults(func=cmd_serve)
    p = sub.add_parser("play", help="Titel suchen und im Terminal abspielen")
    p.add_argument("query", nargs="+")
    p.add_argument("--no-audio", action="store_true", help="ohne Soundkarte (NullOutput)")
    p.add_argument("-v", "--verbose", action="store_true", default=argparse.SUPPRESS)
    p.set_defaults(func=cmd_play)
    p = sub.add_parser("diag", help="Diagnose")
    p.set_defaults(func=cmd_diag)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args: Any = parser.parse_args(argv)
    if args.diag:
        return cmd_diag(args)
    func = getattr(args, "func", None)
    if func is None:
        parser.print_help()
        return 0
    return int(func(args) or 0)


if __name__ == "__main__":
    raise SystemExit(main())
