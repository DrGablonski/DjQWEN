#!/usr/bin/env bash
# Baut den gebuendelten Python-Kern als PyInstaller-Onedir-Bundle:
#
#   macapp/build/core/djqwen-core/
#       djqwen-core        Binary (steuert `djqwen.__main__:main`)
#       _internal/         Python-Laufzeit + alle Abhaengigkeiten (inkl. FFmpeg-Bibliotheken)
#       ffmpeg, ffprobe  CLI fuer yt-dlp-Postprocessing (aus System oder imageio-ffmpeg)
#       voices/*.onnx      Piper-Stimme (Default de_DE-thorsten-medium; per Env austauschbar)
#       Lizenzen.txt       Lizenz-/Attributionshinweise fuer das Bundle
#
# Die Mac-App (bundle.sh) kopiert diesen Ordner nach Contents/Resources/core und
# startet `djqwen-core serve --port <p>` – ohne Python-Installation, ohne Repo.
#
# Aufruf:   macapp/package/build-core.sh          (oder: ci/run.sh pack)
# Venv:     DJQWEN_CORE_VENV  – bestehendes Venv (Ordner oder …/bin/python) statt $ROOT/macapp/build/pack-venv;
#           ein fehlendes Venv wird mit uv (oder python3 -m venv) angelegt. Installiert wird
#           `-e ".[voice]"` + pyinstaller (+ imageio-ffmpeg nur wenn kein System-ffmpeg da ist).
# Abweichungen:
#   DJQWEN_FFMPEG_SOURCE  auto | static (Standard) (nur imageio-ffmpeg) | system | <Pfad>
#   DJQWEN_FFMPEG_SRC     ffmpeg/ffprobe aus diesem Pfad/Ordner nehmen (umgeht die Suche)
#   DJQWEN_PACKAGE_VOICE  0 = keine Stimme einpacken; DJQWEN_VOICE_SRC = lokale .onnx-Datei
#   DJQWEN_CORE_OUT       Zielordner (Standard macapp/build/core)
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
cd "$ROOT"

OUT="${DJQWEN_CORE_OUT:-$ROOT/macapp/build/core}"
CORE="$OUT/djqwen-core"
WORK="$ROOT/macapp/build/pyinstaller-work"
VOICE_NAME="de_DE-thorsten-medium"
VOICE_BASE="https://huggingface.co/rhasspy/piper-voices/resolve/375a0fe641dea077c2a47b4e9a056d6da521eed3/de/de_DE/thorsten/medium/$VOICE_NAME"

VENV="${DJQWEN_CORE_VENV:-$ROOT/macapp/build/pack-venv}"
# Auch einen Python-Pfad akzeptieren (…/bin/python): dann das Venv drumherum benutzen.
if [ -x "$VENV" ] && [ ! -d "$VENV" ]; then
    VENV="$(dirname "$(dirname "$VENV")")"
fi
PY="$VENV/bin/python"

log() { printf '[build-core] %s\n' "$*"; }
mkdir -p "$OUT"

# ------------------------------------------------------------------ 1) Venv
if [ ! -x "$PY" ]; then
    log "Lege Venv an: $VENV"
    if command -v uv >/dev/null; then
        uv venv -q --python 3.12 "$VENV"
    else
        python3 -m venv "$VENV"
    fi
fi
log "Installiere Kern + Abhaengigkeiten (voice-Extra, pyinstaller) in $VENV …"
if command -v uv >/dev/null; then
    uv pip install -q -p "$PY" -e ".[voice]" "pyinstaller>=6"
else
    "$PY" -m pip install -q -e ".[voice]" "pyinstaller>=6"
fi

# ------------------------------------------------------------------ 2) PyInstaller
log "PyInstaller-Build (das dauert eine Weile) …"
"$PY" -m PyInstaller --noconfirm --distpath "$OUT" --workpath "$WORK" \
    "$HERE/djqwen-core.spec" >/dev/null
[ -x "$CORE/djqwen-core" ] || { log "FEHLER: $CORE/djqwen-core fehlt nach dem Build."; exit 1; }

# ------------------------------------------------------------------ 3) ffmpeg/ffprobe
# PyAV bringt die FFmpeg-*Bibliotheken* fuer die Dekodierung selbst mit; die CLI
# `ffmpeg` braucht nur yt-dlp fuer das Postprocessing (Audio-Extraktion, Metadaten).
# Fuer die verteilte App soll die CLI ueberall laufen -> System-ffmpeg nur mit
# Vorsicht: Homebrew-Binaries verweisen auf /opt/homebrew und brechen auf anderen
# Macs. imageio-ffmpeg ist portabel; `auto` (Standard) nimmt zuerst das System,
# sonst das Wheel. `static` erzwingt das Wheel, `system` das System.
ffmpeg_src="${DJQWEN_FFMPEG_SRC:-}"
FFMPEG_MODE="${DJQWEN_FFMPEG_SOURCE:-static}"

find_system_tool() {   # $1 = Name; liefert einen Pfad oder nichts
    local cand
    for cand in "$(command -v "$1" 2>/dev/null || true)" \
                "/opt/homebrew/bin/$1" "/usr/local/bin/$1" "$HOME/.local/bin/$1"; do
        if [ -n "$cand" ] && [ -x "$cand" ]; then printf '%s' "$cand"; return 0; fi
    done
    return 1
}

copied_ffmpeg=0
if [ -n "$ffmpeg_src" ]; then
    if [ -d "$ffmpeg_src" ]; then
        if [ -x "$ffmpeg_src/ffmpeg" ]; then cp "$ffmpeg_src/ffmpeg" "$CORE/ffmpeg"; copied_ffmpeg=1; fi
        if [ -x "$ffmpeg_src/ffprobe" ]; then cp "$ffmpeg_src/ffprobe" "$CORE/ffprobe"; fi
    elif [ -x "$ffmpeg_src" ]; then
        cp "$ffmpeg_src" "$CORE/ffmpeg" && copied_ffmpeg=1
    else
        log "FEHLER: DJQWEN_FFMPEG_SRC ist weder Programm noch Ordner: $ffmpeg_src"
        exit 1
    fi
elif [ "$FFMPEG_MODE" != "static" ]; then
    if ffmpeg_src="$(find_system_tool ffmpeg)"; then
        cp "$ffmpeg_src" "$CORE/ffmpeg" && copied_ffmpeg=1
    elif [ "$FFMPEG_MODE" = "system" ]; then
        log "FEHLER: kein System-ffmpeg gefunden (DJQWEN_FFMPEG_SOURCE=system)"
        exit 1
    fi
fi
if [ $copied_ffmpeg -eq 0 ]; then
    log "Beziehe ein portables ffmpeg aus dem imageio-ffmpeg-Wheel …"
    if command -v uv >/dev/null; then
        uv pip install -q -p "$PY" imageio-ffmpeg==0.6.0
    else
        "$PY" -m pip install -q imageio-ffmpeg==0.6.0
    fi
    ffmpeg_src="$("$PY" -c 'import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())')"
    cp "$ffmpeg_src" "$CORE/ffmpeg" && copied_ffmpeg=1
fi
# FFprobe wird ebenfalls verpackt; wenn es neben dem gefundenen ffmpeg liegt, mitnehmen.
if [ ! -f "$CORE/ffprobe" ] && [ -n "$ffmpeg_src" ] && [ -x "$(dirname "$ffmpeg_src")/ffprobe" ]; then
    cp "$(dirname "$ffmpeg_src")/ffprobe" "$CORE/ffprobe" || true
fi
[ -f "$CORE/ffmpeg" ] || { log "FEHLER: ffmpeg liesse sich nicht beschaffen."; exit 1; }
if [ ! -f "$CORE/ffprobe" ]; then
    "$PY" "$HERE/ffprobe.py" "$CORE/ffprobe"
fi
chmod +x "$CORE/ffmpeg" "$CORE/ffprobe"
"$CORE/ffmpeg" -version >/dev/null
"$CORE/ffprobe" -version >/dev/null

# ------------------------------------------------------------------ 4) Stimme
if [ "${DJQWEN_PACKAGE_VOICE:-1}" != 0 ]; then
    mkdir -p "$CORE/voices"
    voice="$CORE/voices/$VOICE_NAME.onnx"
    if [ -n "${DJQWEN_VOICE_SRC:-}" ]; then
        cp "$DJQWEN_VOICE_SRC" "$voice"
        cp "$DJQWEN_VOICE_SRC.json" "$voice.json"
    else
        curl -fsSL --retry 3 -o "$voice" "$VOICE_BASE.onnx"
        curl -fsSL --retry 3 -o "$voice.json" "$VOICE_BASE.onnx.json"
        "$PY" - "$voice" <<'PYTHON'
import hashlib
import sys
from pathlib import Path

for suffix, digest in [("", "7e64762d8e5118bb578f2eea6207e1a35a8e0c30595010b666f983fc87bb7819"),
                       (".json", "974adee790533adb273a1ac88f49027d2a1b8f0f2cf4905954a4791e79264e85")]:
    if hashlib.sha256(Path(sys.argv[1] + suffix).read_bytes()).hexdigest() != digest:
        raise SystemExit("Falsche Prüfsumme der Piper-Stimme")
PYTHON
    fi
fi

# ------------------------------------------------------------------ 5) Lizenzen
{
    cat <<HEADER
DjQwen – Lizenzenhinweise fuer den gebuendelten Kern
=====================================================
Build: $(date -u +%Y-%m-%dT%H:%MZ)  (Build-Rechner: $(uname -sm))

Dieses Bundle enthaelt Python-Pakete mit ihren eigenen Lizenzen. Die
vollstaendigen Lizenztexte liegen bei den jeweiligen Upstream-Projekten
(PYPI-/GitHub-Seiten); hier: Name, Version und Lizenzangabe.

Zusaetzliche Hinweise:
  * Wiedergabe-, Misch- und Download-Bausteine stammen aus MusikBotMatrix
    (https://github.com/Lndr2501/musikbotmatrix, Autor: Lndr2501).
  * FFmpeg (gebündelte CLI + in PyAV mitgelieferte Bibliotheken): LGPL bzw.
    GPL, je nach Build-Konfiguration – siehe ffmpeg.org.
  * Piper-TTS: siehe Paketmetadaten unten. Die Sprachmodelle unter voices/ stehen unter den Lizenzen
    des piper-voices-Datensatzes: huggingface.co/rhasspy/piper-voices.
HEADER
    "$PY" - <<'EOF'
import importlib.metadata as md

# Build-Werkzeuge aussortieren: sie landen nicht im Frozen-Bundle.
_BUILD_TOOLS = {"djqwen", "pyinstaller", "pyinstaller-hooks-contrib", "altgraph",
                "macholib", "setuptools", "wheel", "pip", "packaging", "imageio-ffmpeg"}
rows = []
for dist in md.distributions():
    name = (dist.metadata["Name"] or "?").strip()
    if not name or name.lower() in _BUILD_TOOLS:
        continue
    lic = (dist.metadata["License-Expression"] or "").strip()
    if not lic:
        raw = (dist.metadata["License"] or "").strip()
        lic = raw.splitlines()[0][:160] if raw else "siehe Upstream-Paket"
    rows.append((name.lower(), f"{name} {dist.version or '?'} – {lic}"))
for _, row in sorted(rows):
    print(row)
EOF
} > "$CORE/Lizenzen.txt"

# ------------------------------------------------------------------ 6) Fazit
size="$(du -sh "$CORE" 2>/dev/null | cut -f1)"
log "Fertig: $CORE ($size)"
log "  ffmpeg:   $([ -f "$CORE/ffmpeg" ] && echo ja || echo NEIN)"
log "  Stimme:   $([ -f "$CORE/voices/$VOICE_NAME.onnx" ] && echo ja || echo nein)"
log "  Lizenzen: $CORE/Lizenzen.txt"