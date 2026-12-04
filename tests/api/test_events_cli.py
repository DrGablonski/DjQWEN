"""EventBus (langsame Clients) und CLI."""

from __future__ import annotations

import subprocess
import sys

from djqwen.__main__ import build_parser, main
from djqwen.events import EventBus
from djqwen.model import Event


async def test_bus_fasst_position_beat_zusammen_und_ist_begrenzt():
    bus = EventBus()
    sub = bus.subscribe(maxsize=8)
    for i in range(100):
        bus.publish(Event("position", {"position": i}))
        bus.publish(Event("beat", {"phase": i}))
    assert len(sub) == 2                       # nur je das neueste
    assert sub.get_nowait().data == {"position": 99}
    assert sub.get_nowait().data == {"phase": 99}
    for i in range(50):
        bus.publish(Event("queue", {"n": i}))
        bus.publish(Event("position", {"position": i}))
    assert len(sub) <= 8                       # Kern wird nie gebremst, Schlange bleibt klein
    got = [sub.get_nowait() for _ in range(len(sub))]
    assert got[-1].type in ("queue", "position")
    assert [e.data["n"] for e in got if e.type == "queue"][-1] == 49
    sub.close()
    assert bus.subscriber_count == 0


async def test_bus_listener_fehler_stoert_nicht():
    bus = EventBus()
    seen = []
    bus.add_listener(lambda ev: 1 / 0)
    bus.add_listener(seen.append)
    sub = bus.subscribe()
    bus.publish(Event("state", {}))
    assert len(seen) == 1 and len(sub) == 1


def test_cli_parser():
    args = build_parser().parse_args(["serve", "--port", "9999", "--insecure", "--no-audio"])
    assert args.port == 9999 and args.insecure and args.no_audio and args.host is None
    args = build_parser().parse_args(["play", "daft", "punk"])
    assert args.query == ["daft", "punk"]


def test_serve_ohne_token_verweigert(monkeypatch, tmp_path):
    for k in ("DJQWEN_TOKEN",):
        monkeypatch.delenv(k, raising=False)
    monkeypatch.setenv("DJQWEN_CONFIG", str(tmp_path / "x.toml"))
    monkeypatch.setenv("DJQWEN_LOG_DIR", str(tmp_path / "logs"))
    assert main(["serve", "--no-audio"]) == 2


def test_python_m_djqwen_diag(tmp_path):
    env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path),
           "DJQWEN_CONFIG": str(tmp_path / "x.toml"), "DJQWEN_DATA_DIR": str(tmp_path / "d"),
           "DJQWEN_CACHE_DIR": str(tmp_path / "c"), "DJQWEN_LOG_DIR": str(tmp_path / "l"),
           "DJQWEN_JELLYFIN_API_KEY": "geheim-jf"}
    out = subprocess.run([sys.executable, "-m", "djqwen", "--diag"], capture_output=True,
                         text=True, env=env, timeout=60)
    assert "DjQwen-Diagnose" in out.stdout
    assert "[OK  ] av" in out.stdout and "daten" in out.stdout
    assert "geheim-jf" not in out.stdout + out.stderr


def test_cli_begrenzt_blas_threads():
    """Ohne das verbrennt numpy/OpenBLAS auf Mehrkernrechnern dauerhaft CPU (Spin-Wait)."""
    import os
    import subprocess
    import sys
    env = {k: v for k, v in os.environ.items()
           if k not in ("OPENBLAS_NUM_THREADS", "OMP_NUM_THREADS", "MKL_NUM_THREADS")}
    out = subprocess.run(
        [sys.executable, "-c", "import os, djqwen.__main__; "
         "print(os.environ['OPENBLAS_NUM_THREADS'], os.environ['OMP_NUM_THREADS'])"],
        env=env, capture_output=True, text=True, check=True).stdout.split()
    assert out == ["1", "1"]
