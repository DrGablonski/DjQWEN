#!/bin/bash
# Läuft auf dem Server: lässt die Prüfkopie (vorher DJQ_FASSUNG=pruef mac-bauen.sh)
# Selbsttests und Selbstaufnahmen durchlaufen (Beispiel und ein erzeugter Musikordner) und holt die Bilder her.
# Aufruf: pruefen-mac.sh [selbsttest|bilder|alles] [zielordner]
set -euo pipefail
hier=$(cd "$(dirname "$0")" && pwd)
config=${DJQ_SSH_CONFIG:-/root/.config/djqwen-mac/ssh.conf}
mac=${DJQ_MAC:-macnb}
was=${1:-alles}
ziel=${2:-/root/baer-neu/app-schnappschuesse}
basis=Library/Caches/DjQwenVorschau

musik=$(mktemp -d)
trap 'rm -rf "$musik"' EXIT
python3 "$hier/testmusik.py" "$musik/musik"
ssh -F "$config" "$mac" "rm -rf $basis/pruefung && mkdir -p $basis/pruefung"
rsync -a -e "ssh -F $config" "$musik/musik" "$mac:$basis/pruefung/"

ssh -F "$config" "$mac" "bash -s -- $was" <<'FERN'
b="$HOME/Library/Caches/DjQwenVorschau"
p="$b/pruefung"
app="$b/pruef/DjQwenPruef.app"
[ -d "$app" ] || { echo "Keine Prüfkopie: DJQ_FASSUNG=pruef mac-bauen.sh" >&2; exit 1; }
# Die Lautstärke des Macs bleibt unberührt: Prüfläufe der App sind selbst stumm.

lauf() {
    name=$1
    shift
    rm -f "$p/$name.log"
    # -g: im Hintergrund, ohne dem Nutzer den Fokus zu nehmen.
    open -n -g -W --stdout "$p/$name.log" --stderr "$p/$name.log" \
        "$app" --args "$@" &
    warten=$!
    for _ in $(seq 1 150); do
        kill -0 "$warten" 2>/dev/null || break
        sleep 1
    done
    if kill -0 "$warten" 2>/dev/null; then
        echo "$name: die App hängt und wird beendet." >&2
        pkill -f "DjQwenPruef.app/Contents/MacOS" || true
    fi
    echo "== $name"
    cat "$p/$name.log"
}

if [ "$1" != bilder ]; then
    lauf beispiel --selbsttest --beispiel
    lauf ordner --selbsttest --daten "$p/daten-test" --testordner "$p/musik"
    lauf gross --selbsttest --viele 50000
fi
if [ "$1" != selbsttest ]; then
    lauf bilder-beispiel --schnappschuss "$p/bilder" --beispiel
    lauf bilder-echt --schnappschuss "$p/bilder" --daten "$p/daten-bilder" --testordner "$p/musik"
fi
FERN

if [ "$was" != selbsttest ]; then
    mkdir -p "$ziel"
    rsync -a --no-owner --no-group --delete -e "ssh -F $config" "$mac:$basis/pruefung/bilder/" "$ziel/"
    echo "Bilder: $ziel"
fi
ssh -F "$config" "$mac" "rm -rf $basis/pruefung"
