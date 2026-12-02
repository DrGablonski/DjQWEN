#!/bin/bash
# Baut aus dem SwiftPM-Release-Binary DjQwen.app (idempotent, ohne Netz).
# Icons werden bei Bedarf aus Assets/musikbot-pink-mac.svg neu gerastert
# (sips + iconutil). Ergebnis: build/DjQwen.app, ad-hoc signiert.
set -euo pipefail
cd "$(dirname "$0")"

LOGO=Assets/musikbot-pink-mac.svg
RES=Sources/DjQwen/Resources

# ---------------------------------------------------------------- 1) Icons
if [ ! -f Assets/AppIcon.icns ] || [ "$LOGO" -nt Assets/AppIcon.icns ]; then
    echo "AppIcon.icns wird erzeugt …"
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    sips -s format png -Z 1024 "$LOGO" --out "$tmp/master.png" >/dev/null
    iset="$tmp/AppIcon.iconset"
    mkdir -p "$iset"
    gen() { sips -z "$2" "$2" "$tmp/master.png" --out "$iset/$1" >/dev/null; }
    gen icon_16x16.png 16
    gen icon_16x16@2x.png 32
    gen icon_32x32.png 32
    gen icon_32x32@2x.png 64
    gen icon_128x128.png 128
    gen icon_128x128@2x.png 256
    gen icon_256x256.png 256
    gen icon_256x256@2x.png 512
    gen icon_512x512.png 512
    cp "$tmp/master.png" "$iset/icon_512x512@2x.png"
    iconutil -c icns "$iset" -o Assets/AppIcon.icns
fi

# App-Ressourcen (Menueleisten-Template 36 px, Plattencover 256 px)
for spec in "TrayIcon.png:36" "CoverIcon.png:256"; do
    f=${spec%%:*}; px=${spec##*:}
    if [ ! -f "$RES/$f" ] || [ "$LOGO" -nt "$RES/$f" ]; then
        echo "$f wird erzeugt …"
        sips -s format png -Z "$px" "$LOGO" --out "$RES/$f" >/dev/null
    fi
done

# ---------------------------------------------------------------- 2) Build
swift build -c release

# ---------------------------------------------------------------- 3) Bundle
APP=build/DjQwen.app
BIN=$(swift build -c release --show-bin-path)
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN/DjQwen" "$APP/Contents/MacOS/DjQwen"
[ -d "$BIN/DjQwen_DjQwen.bundle" ] && cp -R "$BIN/DjQwen_DjQwen.bundle" "$APP/Contents/Resources/"
cp Assets/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"

cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleName</key><string>DjQwen</string>
	<key>CFBundleDisplayName</key><string>DjQwen</string>
	<key>CFBundleIdentifier</key><string>com.gho.djqwen</string>
	<key>CFBundleExecutable</key><string>DjQwen</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>0.1.0</string>
	<key>CFBundleVersion</key><string>1</string>
	<key>LSMinimumSystemVersion</key><string>14.0</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>CFBundleIconFile</key><string>AppIcon</string>
	<key>NSAppTransportSecurity</key>
	<dict><key>NSAllowsArbitraryLoads</key><true/></dict>
</dict>
</plist>
PLIST

# Baer-Bildpaket ins Bundle (Quellordner vorhanden?). Darf spaeter 16 MB werden.
if [ -d ../djqwen/baer_assets ]; then
    rm -rf "$APP/Contents/Resources/baer_assets"
    cp -R ../djqwen/baer_assets "$APP/Contents/Resources/baer_assets"
fi

codesign -s - --force --deep "$APP"
echo "Fertig: $APP"
