#!/bin/bash
# Läuft auf dem Server: Probelauf der Prüfkopie gegen einen echten
# Musikserver, streng nur lesend. Holt die Bilder und löscht die Daten am Mac.
#
# Aufruf: serverprobe.sh [bilderordner] < zugang.json
#   Standardeingabe: eine Zeile {"adresse":"…","benutzer":"…","passwort":"…"}
#   ("art":"jellyfin"|"navidrome" ist freiwillig). Sie wird nur durchgereicht:
#   nie als Argument, in der Umgebung oder in einer Datei.
# Vorher einmal DJQ_FASSUNG=pruef mac-bauen.sh. Umgebung: DJQ_SSH_CONFIG, DJQ_MAC (Vorgabe macnb),
# DJQ_PROBE_OPTIONEN (etwa --ohne-netzsuche).
set -euo pipefail
config=${DJQ_SSH_CONFIG:-/root/.config/djqwen-mac/ssh.conf}
mac=${DJQ_MAC:-macnb}
ziel=${1:-/root/baer-neu/serverprobe}
fern=(ssh -F "$config")
programm="Library/Caches/DjQwenVorschau/pruef/DjQwenPruef.app/Contents/MacOS/djqwen-pruef"

# -n: die Zugangszeile bleibt für den eigentlichen Lauf liegen.
"${fern[@]}" -n "$mac" 'if pgrep -f "DjQwenPruef.app/Contents/MacOS" >/dev/null; then
    echo "Ein Prüflauf läuft noch." >&2; exit 1; fi'
daten=$("${fern[@]}" -n "$mac" 'mktemp -d /tmp/djq-probe.XXXXXX')
aufraeumen() {
    "${fern[@]}" -n "$mac" "rm -rf '$daten'" || echo "Bitte am Mac löschen: $daten" >&2
}
trap aufraeumen EXIT

status=0
"${fern[@]}" "$mac" "'$programm' --serverprobe --daten '$daten/daten' \
    --schnappschuss '$daten/bilder' ${DJQ_PROBE_OPTIONEN:-}" || status=$?
mkdir -p "$ziel"
rsync -a --no-owner --no-group -e "${fern[*]}" "$mac:$daten/bilder/" "$ziel/" </dev/null ||
    echo "Keine Bilder geholt." >&2
echo "Bilder: $ziel"
exit "$status"
