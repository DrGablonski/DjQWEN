#!/bin/bash
# Läuft auf dem Mac im gespiegelten Projekt: bauen, Bündel zusammensetzen, signieren.
# Vorgabe ist die Vorschau, sie kommt nach /Applications, außer dort benutzt sie gerade
# jemand. DJQ_FASSUNG=pruef legt die Kopie für Prüfläufe unter …/DjQwenVorschau/pruef ab
# (eigene Kennung, ohne Dock-Symbol). Mit DJQ_FASSUNG=fertig entstehen
# „DjQwen.app“ und das Abbild dazu unter …/DjQwenVorschau/fertig, ohne zu installieren.
set -euo pipefail
wurzel=$(cd "$(dirname "$0")/../../.." && pwd)
basis="$HOME/Library/Caches/DjQwenVorschau"
# Vorgabe: die erste Entwickler-Identität im Schlüsselbund.
identitaet=${DJQ_IDENTITAET:-$(security find-identity -v -p codesigning | sed -n 's/.*"\(Apple Development: .*\)"/\1/p' | head -1)}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$wurzel/crates/djqwen-app/Cargo.toml" | head -1)

case "${DJQ_FASSUNG:-vorschau}" in
    vorschau)
        name="DjQwen Vorschau"
        kennung=com.gho.djqwen.vorschau
        programm=djqwen-vorschau
        app="$basis/$name.app"
        ;;
    pruef)
        name="DjQwen Prüflauf"
        kennung=com.gho.djqwen.pruef
        programm=djqwen-pruef
        app="$basis/pruef/DjQwenPruef.app"
        ;;
    fertig)
        name=DjQwen
        kennung=com.gho.djqwen2
        programm=DjQwen
        app="$basis/fertig/$name.app"
        ;;
    *)
        echo "DJQ_FASSUNG: vorschau, pruef oder fertig." >&2
        exit 2
        ;;
esac

stand=$(pmset -g batt | grep -Eo '[0-9]+%' | head -1 | tr -d '%')
if pmset -g batt | grep -q "Battery Power" && [ "${stand:-100}" -lt 15 ]; then
    echo "Akku bei ${stand} %: es wird nicht gebaut." >&2
    exit 3
fi

cd "$wurzel"
# Zurückhaltend bauen: nebenher darf anderes rechnen (Videos, Musik, Schnitt).
CARGO_TARGET_DIR="$basis/target" nice -n 10 "$HOME/.cargo/bin/cargo" build --release -j "${DJQ_JOBS:-4}" -p djqwen-app

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/de.lproj"
cp "$basis/target/release/djqwen-vorschau" "$app/Contents/MacOS/$programm"
plist="$app/Contents/Info.plist"
cp crates/djqwen-app/resources/Info.plist "$plist"
for paar in "CFBundleDisplayName $name" "CFBundleName $name" "CFBundleIdentifier $kennung" \
    "CFBundleExecutable $programm" "CFBundleShortVersionString $version"; do
    /usr/libexec/PlistBuddy -c "Set :${paar%% *} ${paar#* }" "$plist"
done
if [ "$programm" = djqwen-pruef ]; then
    /usr/libexec/PlistBuddy -c "Add :LSUIElement bool true" "$plist"
fi
printf '"CFBundleDisplayName" = "%s";\n' "$name" >"$app/Contents/Resources/de.lproj/InfoPlist.strings"

satz="$basis/AppIcon.iconset"
rm -rf "$satz"
mkdir -p "$satz"
for punkte in 16 32 128 256 512; do
    sips -z $punkte $punkte crates/djqwen-app/resources/AppIcon.png --out "$satz/icon_${punkte}x${punkte}.png" >/dev/null
    doppelt=$((punkte * 2))
    sips -z $doppelt $doppelt crates/djqwen-app/resources/AppIcon.png --out "$satz/icon_${punkte}x${punkte}@2x.png" >/dev/null
done
iconutil -c icns -o "$app/Contents/Resources/AppIcon.icns" "$satz"
rm -rf "$satz"

# Der Film des Bären; ohne ihn läuft die App, nur ohne Bär.
if [ -f "$basis/baer-film/inhalt.txt" ]; then
    cp -Rc "$basis/baer-film" "$app/Contents/Resources/baer"
else
    echo "Hinweis: kein Film unter $basis/baer-film, die App kommt ohne Bär." >&2
fi

if codesign --force --options runtime --sign "$identitaet" "$app" 2>"$basis/codesign.log"; then
    echo "signiert: $identitaet"
else
    echo "Signieren mit der Entwickler-Identität gescheitert: $(cat "$basis/codesign.log")"
    codesign --force --sign - "$app"
    echo "signiert: ad hoc"
fi
rm -f "$basis/codesign.log"
codesign --verify --strict "$app"

if [ "$programm" = DjQwen ]; then
    abbild="$basis/fertig/DjQwen-$version.dmg"
    inhalt="$basis/fertig/abbild"
    rm -rf "$inhalt" "$abbild"
    mkdir -p "$inhalt"
    ditto "$app" "$inhalt/$name.app"
    ln -s /Applications "$inhalt/Programme"
    hdiutil create -quiet -volname DjQwen -srcfolder "$inhalt" -format UDZO "$abbild"
    rm -rf "$inhalt"
    echo "fertig: $app"
    echo "Abbild: $abbild"
elif [ "$programm" = djqwen-pruef ]; then
    echo "Prüfkopie: $app"
else
    # Nur die eigene Vorschau ersetzen, nie DjQwen.app, und nie unter einem Nutzer weg:
    # eine Instanz ohne Prüfschalter wird gerade benutzt.
    ziel="/Applications/DjQwen Vorschau.app"
    if pgrep -fl "$ziel/Contents/MacOS/" |
        grep -Ev -- '--(selbsttest|schnappschuss|serverprobe|messen)' | grep -q .; then
        echo "Die Vorschau wird gerade benutzt: nicht installiert, gebaut liegt sie in $app" >&2
    else
        rm -rf "$ziel"
        ditto "$app" "$ziel"
        rm -rf "$app"
        echo "installiert: $ziel"
    fi
fi
