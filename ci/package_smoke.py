"""Gebündelten Kern ohne Checkout und ohne installierte Python-Pakete offline prüfen."""

import json
import math
import secrets
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import wave
from pathlib import Path


def check(binary: Path, work: Path) -> None:
    with wave.open(str(work / "Klangprobe.wav"), "wb") as wav:
        wav.setparams((1, 2, 24000, 0, "NONE", ""))
        wav.writeframes(b"".join(struct.pack("<h", int(4000 * math.sin(i * 0.1))) for i in range(360000)))
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    token = secrets.token_hex()
    cfg = work / "config.toml"
    cfg.write_text("[youtube]\nenabled = false\n")
    env = {"HOME": str(work), "PATH": "/usr/bin:/bin", "DJQWEN_TOKEN": token,
           "DJQWEN_CONFIG": str(cfg), "DJQWEN_MUSIC_FOLDER": str(work),
           "DJQWEN_DATA_DIR": str(work / "data"), "DJQWEN_CACHE_DIR": str(work / "cache"),
           "DJQWEN_LOG_DIR": str(work / "log")}
    if (binary.parent / "ffmpeg").exists():
        env["PATH"] = str(binary.parent) + ":/usr/bin:/bin"
        for name in ("ffmpeg", "ffprobe"):
            subprocess.run([binary.parent / name, "-version"], check=True, stdout=subprocess.DEVNULL,
                           cwd=work, env=env, timeout=15)
    voice = binary.parent / "voices/de_DE-thorsten-medium.onnx"
    if voice.is_file():
        env["DJQWEN_PIPER_VOICE"] = str(voice)
    diag = subprocess.run([binary, "diag"], cwd=work, env=env, timeout=30, text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    for module in ["av", "numpy", "aiohttp", "yt_dlp", "PIL"] + (["sounddevice"] if sys.platform == "darwin" else []):
        assert f"[OK  ] {module}:" in diag.stdout, diag.stdout
    if voice.is_file():
        assert "[OK  ] piper:" in diag.stdout, diag.stdout
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def call(path, body=None):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", data=data,
                                     headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
        with opener.open(req, timeout=4) as response:
            return json.load(response)

    proc = subprocess.Popen([binary, "serve", "--no-audio", "--port", str(port)], cwd=work, env=env)
    try:
        for _ in range(300):
            if proc.poll() is not None:
                raise RuntimeError("Kern vorzeitig beendet")
            try:
                health = call("/healthz")
                break
            except urllib.error.URLError:
                time.sleep(0.1)
        else:
            raise TimeoutError("Kern startet nicht")
        assert health["ok"] and health["version"] != "0", health
        if len(sys.argv) > 2:
            assert health["version"] == sys.argv[2], health
        track = call("/api/v1/search?q=Klangprobe")["results"]["file"][0]
        call("/api/v1/queue/edit", {"action": "end", "values": [track["ref"]]})
        for _ in range(125):
            state = call("/api/v1/state")
            if state["state"] == "playing" and (not voice.is_file() or state["dj"]["speaking"]):
                print("Kern", health["version"], "spielt die lokale Klangprobe.",
                      "Piper-Ansage aktiv." if voice.is_file() else "Ohne Stimme gebaut.")
                break
            time.sleep(0.1)
        else:
            raise RuntimeError("Keine Wiedergabe")
    finally:
        if proc.poll() is None:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
                raise
    assert proc.returncode == 0


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        check(Path(sys.argv[1]).resolve(), Path(folder))
