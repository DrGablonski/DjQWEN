#!/usr/bin/env bash
#
# Pluesch-Baer v3 auf dem Mac rendern (Blender mit GPU) und als Clip-Paket in die
# DjQwen-App einspielen.
#
#   ./render_baer_mac.sh
#
# Klont (beim zweiten Lauf: aktualisiert) das Repo musikbotmatrix in ein
# Arbeitsverzeichnis, rendert Buehne (--stage), DJ-Pult (--desk) und ALLE
# Tanzclips bei --scale 1.5 (Standard-Samples), packt alles mit pack.py (WebP)
# und ersetzt das Paket unter
# macapp/Sources/DjQwen/BaerClips (relativ zu diesem Skript).
#
# Blender-Pfad ueberschreiben:   BLENDER=/pfad/zu/blender ./render_baer_mac.sh
# Anderer Rendermassstab:        SCALE=1.5 ./render_baer_mac.sh
# Anderes Arbeitsverzeichnis:    WORK_DIR=/pfad ./render_baer_mac.sh
#
# Benoitigt: Blender, git, python3 mit Pillow (wird bei Bedarf nachinstalliert).
set -euo pipefail

# Standard: Blender-App auf dem Mac; per BLENDER=... ueberschreibbar.
BLENDER=${BLENDER:-/Applications/Blender.app/Contents/MacOS/Blender}
REPO_URL=${REPO_URL:-https://github.com/Lndr2501/musikbotmatrix}
SCALE=${SCALE:-1.5}

# Zielort des Pakets – relativ zum Speicherort dieses Skripts (macapp/tools/).
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DEST="$SCRIPT_DIR/../Sources/DjQwen/BaerClips"

# Persistentes Arbeitsverzeichnis -> zweiter Lauf pulled statt neu zu klonen.
WORK_DIR=${WORK_DIR:-${TMPDIR:-/tmp}/baer-render}
REPO="$WORK_DIR/musikbotmatrix"
CLIPS="$WORK_DIR/clips"

[ -x "$BLENDER" ] || { echo "Blender nicht gefunden: $BLENDER  (BLENDER=/pfad setzen)" >&2; exit 1; }
command -v git     >/dev/null || { echo "git fehlt" >&2; exit 1; }
command -v python3 >/dev/null || { echo "python3 fehlt" >&2; exit 1; }
python3 -c "import PIL" 2>/dev/null || pip3 install --quiet Pillow

mkdir -p "$WORK_DIR"
if [ -d "$REPO/.git" ]; then
  echo ">> Aktualisiere $REPO"
  git -C "$REPO" fetch --depth 1 origin
  git -C "$REPO" reset --hard "$(git -C "$REPO" rev-parse --abbrev-ref origin/HEAD 2>/dev/null || echo origin/main)"
else
  echo ">> Klone $REPO_URL -> $REPO"
  git clone --depth 1 "$REPO_URL" "$REPO"
fi

SCRIPT="$REPO/tools/baer3d/baer3d.py"
PACK="$REPO/tools/baer3d/pack.py"
[ -f "$SCRIPT" ] || { echo "Renderer fehlt: $SCRIPT" >&2; exit 1; }
BAER=("$BLENDER" -b --factory-startup -P "$SCRIPT" --)

rm -rf "$CLIPS"; mkdir -p "$CLIPS"

echo ">> 1/4  Buehne (--stage)"
"${BAER[@]}" --out "$CLIPS" --scale "$SCALE" --stage
echo ">> 2/4  DJ-Pult (--desk)"
"${BAER[@]}" --out "$CLIPS" --scale "$SCALE" --desk
echo ">> 3/4  alle Clips (inkl. *_open und *@in/*@out)"
"${BAER[@]}" --out "$CLIPS" --scale "$SCALE"

echo ">> 4/4  packen (WebP) + einspielen"
rm -rf "$WORK_DIR/BaerClips"
python3 "$PACK" "$CLIPS" "$WORK_DIR/BaerClips"

README_TXT="$(cat "$DEST/README.txt" 2>/dev/null || true)"
rm -rf "$DEST"
mkdir -p "$(dirname "$DEST")"
cp -R "$WORK_DIR/BaerClips" "$DEST"
[ -n "$README_TXT" ] && printf '%s\n' "$README_TXT" > "$DEST/README.txt"

echo "Fertig. Paket liegt in: $DEST"
du -sh "$DEST"
