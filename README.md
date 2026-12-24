# DjQwen

DjQwen spielt Musik aus Jellyfin, lokalen Ordnern und YouTube. Die Mac-App startet
den Player selbst. Der DJ kann passende Titel nachlegen und Übergänge mit einer
deutschen Piper-Stimme moderieren. Ein OpenAI-kompatibles Sprachmodell ist optional.

## Erste Schritte auf dem Mac

Die vollständige App braucht macOS 14 oder neuer. Das Paket muss zur Prozessorarchitektur
des Macs passen. Im GitHub-Workflow **Mac-App bauen** entsteht ein Testpaket als
Artefakt. Das ZIP enthält eine lokal signierte App ohne Apple-Notarisierung.
macOS kann den Start eines heruntergeladenen Testpakets blockieren. Für den lokalen
Build siehe unten.

1. ZIP entpacken, **DjQwen.app** in Programme kopieren und öffnen. Das vollständige
   Paket enthält den Python-Kern, FFmpeg, FFprobe und standardmäßig die Piper-Stimme.
2. In der Einrichtung einen Musikordner auswählen oder Jellyfin-URL und API-Schlüssel
   eintragen. Du kannst beide Schritte überspringen und zuerst über YouTube suchen.
   Dafür brauchst du Internet und einen verfügbaren Titel.
3. Optional die Basis-URL eines kompatiblen KI-Servers und seinen Modellnamen angeben.
   Die App speichert Schlüssel im macOS-Schlüsselbund. Nach einem lokal signierten
   Neubau kann macOS den Zugriff erneut abfragen.
4. Unter **Audio** den Status der Dienste prüfen und als ersten Musikwunsch einen
   Titel auswählen. Die Einrichtung lässt sich unter **Einstellungen → Allgemein**
   erneut öffnen.

Mit **⌘F** suchst du Musik. Die Pfeiltasten wählen einen Treffer, **↩** spielt ihn
und **⌘↩** stellt ihn als Nächstes an. Für den DJ wählst du einen Starttitel oder ein
Stimmungsradio. Herzen speichern Titel in der lokalen Playlist **Favoriten**.
Empfehlungen berücksichtigen Hörverlauf, übersprungene Titel und, soweit vorhanden,
Tempo, Energie und Tonart.

In der Warteschlange kannst du mehrere Titel auswählen, mit **⌫** entfernen und mit
**⌘Z** die letzte Entfernung rückgängig machen, solange die Queue unverändert ist.
Beim Albumstart ersetzt **Queue ersetzen** die kommenden Titel. **Anstellen** fügt sie
vorne oder hinten ein. Sammlungen und einzelne Sammelaktionen unterstützen bis zu
5.000 Titel.

## Frag DjQwen

- „Suche Jazz“, danach „Spiel den zweiten“
- „Mehr wie dieser Song“ oder „Mehr davon, aber etwas schneller“ bei vorhandenen Tempodaten
- „Mach eine Playlist für den Sommerabend“
- „Stoppe in 30 Minuten“

Ohne KI erkennt der Kern feste Befehle und verwendet Vorlagen für Ansagen.
Mit KI erhält der konfigurierte Server auch den aktuellen Titel, bis zu vier
Gesprächsrunden und gegebenenfalls Suchtreffer. **Verlauf leeren** löscht den
Dialog und die letzte Trefferliste im laufenden Kern. Die Musikstatistik bleibt.
Unter **Einstellungen → DJ** lassen sich Stil und Häufigkeit der Ansagen ändern.

## Selbst bauen

Auf einem Mac mit Xcode und Swift 6, den Kommandozeilenwerkzeugen und uv im
Projektordner ausführen. Für den vollständigen Build werden Pakete, Sprachmodell
und Medienwerkzeuge heruntergeladen.

```bash
bash macapp/bundle.sh
open macapp/build/DjQwen.app
```

Der Build prüft den eingebetteten Kern mit einem lokalen Testton ohne Lautsprecher.
Optional lässt sich mit `SIGN_IDENTITY` eine Signaturidentität angeben.
`DJQWEN_PACKAGE_VOICE=0` lässt das Modell weg. Eine eigene Stimme ist mit
`DJQWEN_VOICE_SRC=/pfad/stimme.onnx` und der zugehörigen Datei
`stimme.onnx.json` möglich. `DJQWEN_FFMPEG_SRC` akzeptiert einen Ordner mit
ausführbaren portablen Programmen `ffmpeg` und `ffprobe`.
Paketinformationen stehen im eingebetteten Ordner `Contents/Resources/core`
in `Lizenzen.txt`. Vor einer Weiterverteilung die Lizenzbedingungen der
konkreten Pakete, Medienwerkzeuge und Stimme prüfen.

Der Workflow läuft manuell oder für ein zur Projektversion passendes Tag wie
`v0.3.0`. Er lädt das ZIP als Build-Artefakt hoch. Es gibt keine automatische
Veröffentlichung als GitHub-Release.

## Rust-App

Unter `crates/` liegt eine zweite, eigenständige Mac-App (Rust, AppKit). Sie braucht
weder den Python-Kern noch `macapp/`. Logik, Quellen und Ton lassen sich auch unter
Linux prüfen:

```bash
ci/run.sh rust-lint rust-test
```

Gebaut wird auf dem Mac; die Skripte unter `crates/djqwen-app/scripts` laufen auf dem
Entwicklungsrechner und erreichen ihn per SSH (`DJQ_SSH_CONFIG`, `DJQ_MAC`).

```bash
crates/djqwen-app/scripts/mac-bauen.sh                 # Vorschau nach /Applications
DJQ_FASSUNG=pruef crates/djqwen-app/scripts/mac-bauen.sh
crates/djqwen-app/scripts/pruefen-mac.sh               # Selbsttests und Bilder, lautlos
DJQ_FASSUNG=fertig crates/djqwen-app/scripts/mac-bauen.sh
```

`pruef` ist die Kopie für Prüfläufe: eigene Kennung, kein Dock-Symbol, keine
Medientasten. Die Endfassung (`DjQwen.app` samt DMG) liegt danach auf dem Mac unter
`~/Library/Caches/DjQwenVorschau/fertig` und wird nicht installiert. Eine Vorschau, die
gerade benutzt wird, ersetzt das Bauskript nicht.

## Entwicklung

```bash
uv venv --python 3.12
uv pip install -e ".[dev]"
.venv/bin/djqwen diag
ci/run.sh py-lint py-unit py-e2e
```

Für die schlanke App auf dem Mac mit `bash macapp/bundle.sh --dev` bauen.
Standardpfad ist `~/DjQwen/.venv/bin/python`. Bei einem anderen Checkout in
**Kern & Pfade** den Projektordner wählen oder `DJQWEN_REPO` und
`DJQWEN_PYTHON` setzen. Diese Einstellungen haben Vorrang vor dem eingebetteten
Kern. Für YouTube-Downloads im Entwicklerbetrieb z. B. `brew install ffmpeg`
verwenden. Für Ansagen zusätzlich `uv pip install -e ".[voice]"` ausführen und
in der App die Stimme auswählen.

Die API hört lokal auf 127.0.0.1. Die App erzeugt pro Start ein Token.
Konfiguration und TOML-Pfade sind in [config.py](djqwen/config.py) beschrieben.
Wenn die App ein Jellyfin- oder KI-Profil verwaltet, werden auch explizit entfernte
Zugangsdaten beim nächsten Start berücksichtigt. Bei Startproblemen unter
**Kern & Pfade** den Port, das Programm und das Log prüfen.

`ci/run.sh mac-build swift-e2e` nutzt auf dem Mac die native Toolchain. Unter Linux
setzt der Mac-Compile-Check ein eingerichtetes macOS-SDK mit xtool voraus.
`ci/run.sh pack` baut und prüft das Kernpaket für die aktuelle Plattform.
Für die Bedienprüfung auf macOS siehe [Mac-Testplan](ci/MAC_TEST.md).

Wiedergabe-, Misch- und Download-Bausteine stammen ursprünglich aus
[MusikBotMatrix](https://github.com/Lndr2501/musikbotmatrix) von Lndr2501.
