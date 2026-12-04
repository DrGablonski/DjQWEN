"""E2E-Testumgebung: echter ``djqwen serve``-Prozess gegen Offline-Fakes.

Startet in einem frischen Arbeitsverzeichnis
  * Fake-Jellyfin und Fake-LLM (dieselben wie in ``djqwen.api.testing``) auf freien Ports,
  * Test-Audiodateien fuer die Datei-Quelle,
  * ``python -m djqwen serve --insecure --no-audio`` mit isoliertem HOME/XDG/Config
    (keine DJQWEN_*-Variablen aus der Umgebung, yt-dlp durch ``fakemods/yt_dlp`` ersetzt),
fuehrt dann das Kommando hinter ``--`` aus und faehrt alles sauber herunter. Exit-Code:
der des Kommandos; ungleich 0 auch dann, wenn der Kern nicht sauber (Code 0) endet.

Das Kommando bekommt:
  DJQWEN_E2E_URL           http://127.0.0.1:<port>  (Kern)
  DJQWEN_E2E_PORT          <port>
  DJQWEN_E2E_JELLYFIN_URL  URL des Fake-Jellyfin (``/_e2e/requests`` listet Sessions-Meldungen)
  DJQWEN_E2E_WORKDIR       Arbeitsverzeichnis (Daten, Cache, Logs, server.log)

Nutzung:  python ci/e2e/stack.py [--workdir DIR] -- pytest ci/e2e -q
"""

from __future__ import annotations

import argparse
import asyncio
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

from aiohttp import web

from djqwen.api.testing import JF_KEY, FakeJellyfin, FakeLlm
from djqwen.audio.testing import write_tone

HERE = Path(__file__).resolve().parent
TRACK_SECONDS = 3.0          # NullOutput laeuft in Echtzeit (speed=1.0) – kurze Titel


def log(msg: str) -> None:
    print(f"[e2e-stack] {msg}", flush=True)


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


async def start_app(app: web.Application) -> tuple[web.AppRunner, str]:
    runner = web.AppRunner(app, access_log=None)
    await runner.setup()
    site = web.TCPSite(runner, "127.0.0.1", 0)
    await site.start()
    port = site._server.sockets[0].getsockname()[1]   # type: ignore[union-attr]
    return runner, f"http://127.0.0.1:{port}"


def server_env(work: Path, jf_url: str, llm_url: str, media: Path) -> dict[str, str]:
    """Umgebung des Kerns: nichts vom echten Nutzer (HOME, XDG, DJQWEN_*) durchreichen."""
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("DJQWEN_", "XDG_")) and k not in ("HOME", "PYTHONPATH")}
    home = work / "home"
    config = work / "config.toml"
    config.write_text(
        "# erzeugt von ci/e2e/stack.py\n"
        "[jellyfin]\n"
        f'url = "{jf_url}"\n'
        f'api_key = "{JF_KEY}"\n'
        "[llm]\n"
        f'base_url = "{llm_url}/v1"\n'
        'model = "fake"\n'
        'api_key = "sk-e2e"\n'
        "[audio]\n"
        "crossfade_seconds = 1\n"
        "[files]\n"
        f'roots = ["{media}"]\n',
        encoding="utf-8")
    env.update({
        "HOME": str(home),
        "XDG_CONFIG_HOME": str(home / ".config"),
        "XDG_DATA_HOME": str(home / ".local" / "share"),
        "XDG_CACHE_HOME": str(home / ".cache"),
        "XDG_STATE_HOME": str(home / ".local" / "state"),
        "DJQWEN_CONFIG": str(config),
        "DJQWEN_DATA_DIR": str(work / "data"),
        "DJQWEN_CACHE_DIR": str(work / "cache"),
        "DJQWEN_LOG_DIR": str(work / "logs"),
        "PYTHONPATH": str(HERE / "fakemods"),
        "PYTHONUNBUFFERED": "1",
    })
    return env


def wait_healthy(proc, url: str, timeout: float = 30.0) -> None:
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if proc.poll() is not None:
            raise RuntimeError(f"Kern vorzeitig beendet (Code {proc.returncode})")
        try:
            with urllib.request.urlopen(url + "/healthz", timeout=1) as r:
                if r.status == 200:
                    return
        except OSError:
            pass
        time.sleep(0.1)
    raise RuntimeError("Kern nicht rechtzeitig bereit (/healthz)")


async def run(args: argparse.Namespace) -> int:
    work = Path(args.workdir) if args.workdir else Path(tempfile.mkdtemp(prefix="djqwen-e2e-"))
    if work.exists() and any(work.iterdir()):
        shutil.rmtree(work)
    work.mkdir(parents=True, exist_ok=True)
    (work / "home").mkdir()
    media = work / "media"
    media.mkdir()
    for name, freq in (("Alpha", 300), ("Beta", 500), ("Gamma", 700)):
        write_tone(media / f"Testband - {name}.wav", [(TRACK_SECONDS, freq, 0.4)])

    jf = FakeJellyfin(work, TRACK_SECONDS)
    jf_app = jf.app()

    async def e2e_requests(_r):   # Prueftuer fuer die Tests: was hat der Kern gemeldet?
        return web.json_response([{"method": m, "path": p} for m, p, _b in jf.requests])
    # Die Fake-Auth-Middleware verlangt den Jellyfin-Schluessel auch hier.
    jf_app.router.add_get("/_e2e/requests", e2e_requests)
    jf_runner, jf_url = await start_app(jf_app)
    llm_runner, llm_url = await start_app(FakeLlm().app())
    log(f"Fake-Jellyfin {jf_url}, Fake-LLM {llm_url}, Arbeitsordner {work}")

    port = free_port()
    url = f"http://127.0.0.1:{port}"
    env = server_env(work, jf_url, llm_url, media)
    server_log = open(work / "server.log", "wb")
    cmd = [sys.executable, "-m", "djqwen", "serve", "--insecure", "--no-audio",
           "--port", str(port)]
    log("starte " + " ".join(cmd[1:]))
    proc = subprocess.Popen(cmd, env=env, cwd=work, stdout=server_log,
                            stderr=subprocess.STDOUT)
    rc = 1
    server_ok = False
    try:
        await asyncio.to_thread(wait_healthy, proc, url)
        log(f"Kern bereit: {url}")
        child_env = {**os.environ, "DJQWEN_E2E_URL": url, "DJQWEN_E2E_PORT": str(port),
                     "DJQWEN_E2E_JELLYFIN_URL": jf_url, "DJQWEN_E2E_JELLYFIN_KEY": JF_KEY,
                     "DJQWEN_E2E_WORKDIR": str(work)}
        child = await asyncio.create_subprocess_exec(*args.command, env=child_env)
        rc = await child.wait()
        log(f"Kommando beendet: Code {rc}")
    except Exception as exc:  # noqa: BLE001
        log(f"FEHLER: {exc}")
        rc = rc or 1
    finally:
        if proc.poll() is None:
            proc.send_signal(signal.SIGTERM)
            try:
                await asyncio.to_thread(proc.wait, 20)
            except subprocess.TimeoutExpired:
                log("Kern reagiert nicht auf SIGTERM – kill")
                proc.kill()
                proc.wait()
        server_ok = proc.returncode == 0
        log(f"Kern beendet: Code {proc.returncode}" + ("" if server_ok else "  (NICHT sauber)"))
        server_log.close()
        await jf_runner.cleanup()
        await llm_runner.cleanup()

    text = (work / "server.log").read_text(errors="replace")
    bad = [ln for ln in text.splitlines() if "Traceback" in ln]
    if rc != 0 or not server_ok or bad:
        if bad:
            log("Traceback im Kern-Log")
        log("---- server.log (Ende) ----")
        print("\n".join(text.splitlines()[-60:]), flush=True)
    if rc == 0 and (not server_ok or bad):
        rc = 1
    if rc == 0 and not args.workdir:
        shutil.rmtree(work, ignore_errors=True)
    return rc


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--workdir", help="Arbeitsordner (wird geleert; bleibt danach liegen)")
    ap.add_argument("command", nargs=argparse.REMAINDER)
    args = ap.parse_args()
    if args.command and args.command[0] == "--":
        args.command = args.command[1:]
    if not args.command:
        ap.error("Kommando hinter -- fehlt")
    return asyncio.run(run(args))


if __name__ == "__main__":
    sys.exit(main())
