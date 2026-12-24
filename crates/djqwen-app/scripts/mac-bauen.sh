#!/bin/bash
# Läuft auf dem Server: spiegelt Quellen und Bärenfilm aufs MacBook und baut dort.
# Umgebung: DJQ_SSH_CONFIG, DJQ_MAC (Vorgabe macnb), DJQ_BAER_FILM (Vorgabe
# /root/baer-neu/baer-film), DJQ_FASSUNG (vorschau oder fertig, siehe bundle.sh).
set -euo pipefail
wurzel=$(cd "$(dirname "$0")/../../.." && pwd)
config=${DJQ_SSH_CONFIG:-/root/.config/djqwen-mac/ssh.conf}
mac=${DJQ_MAC:-macnb}
film=${DJQ_BAER_FILM:-/root/baer-neu/baer-film}
basis=Library/Caches/DjQwenVorschau
fern=(ssh -F "$config")

"${fern[@]}" "$mac" "mkdir -p $basis/quellen/crates $basis/baer-film"
rsync -a -e "${fern[*]}" "$wurzel/Cargo.toml" "$wurzel/Cargo.lock" "$mac:$basis/quellen/"
# Alle Pakete spiegeln: der Arbeitsbereich braucht jedes Manifest unter crates/.
rsync -a --delete --exclude target -e "${fern[*]}" "$wurzel/crates/" "$mac:$basis/quellen/crates/"
# Nach Inhalt vergleichen: übertragen wird nur, was fehlt oder anders ist.
if [ -f "$film/inhalt.txt" ]; then
    rsync -rt --checksum --delete -e "${fern[*]}" "$film/" "$mac:$basis/baer-film/"
fi
"${fern[@]}" "$mac" "DJQ_FASSUNG=${DJQ_FASSUNG:-vorschau} DJQ_JOBS=${DJQ_JOBS:-4} bash $basis/quellen/crates/djqwen-app/scripts/bundle.sh"
