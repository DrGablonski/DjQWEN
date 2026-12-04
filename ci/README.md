# CI

Ein Einstiegspunkt für alles: **`ci/run.sh`** (lokal und auf dem Runner identisch).

```bash
ci/run.sh                    # alle Stufen
ci/run.sh py-unit py-e2e     # nur Python (läuft überall, z. B. GitHub)
ci/run.sh --release          # zusätzlich Mac-App im Release-Modus bauen
ci/run.sh --fail-fast        # nach der ersten roten Stufe aufhören
```

Exit-Code 0 nur, wenn alle gewählten Stufen grün sind. Am Ende steht eine Zusammenfassung mit
Laufzeit je Stufe; die Ausgabe jeder Stufe liegt zusätzlich in `ci/.out/<stufe>.log`.

| Stufe | Was |
|---|---|
| `setup` | eigenes `.venv` im Checkout (uv, Python 3.12) + `pip install -e .[dev]`; prüft, dass `djqwen` aus *diesem* Checkout kommt |
| `py-unit` | `pytest tests` (offline); Fehlschläge werden **einmal** einzeln wiederholt (`--last-failed`) – grün erst in der Wiederholung steht als „flaky“ in der Zusammenfassung (`DJQWEN_CI_NO_RETRY=1` schaltet das ab). Grund: getaktete Engine-Tests (`tests/audio/test_engine.py`) können auf extrem überlastetem Rechner einen Takt verpassen |
| `py-e2e` | `ci/e2e/stack.py` startet den echten `djqwen serve --insecure --no-audio`, dann `pytest ci/e2e` (HTTP + WebSocket) |
| `mac-build` | Mac-App (`macapp/`) mit xtool gegen das macOS-SDK kompilieren (`--swift-sdk arm64-apple-macosx`) – nur Compile-Check |
| `swift-e2e` | `ci/swift-e2e` unter Linux bauen und gegen einen echten Kern laufen lassen |

## E2E-Umgebung (`ci/e2e/stack.py`)

- frisches Arbeitsverzeichnis, `HOME`/`XDG_*`/`DJQWEN_CONFIG` zeigen hinein, keine `DJQWEN_*`
  aus der Umgebung – die echte Nutzerkonfiguration wird nie gelesen;
- Fake-Jellyfin und Fake-LLM aus `djqwen.api.testing` auf freien Ports, eingetragen per
  `config.toml`; yt-dlp ersetzt `ci/e2e/fakemods/yt_dlp` (per `PYTHONPATH`, kein Netz);
- drei Testtöne als Datei-Quelle, Wiedergabe über `NullOutput` in Echtzeit (Titel à 3 s);
- nach dem Testkommando: `SIGTERM`, der Kern muss mit Code 0 enden und darf keinen Traceback
  geloggt haben, sonst ist die Stufe rot (Ende von `server.log` wird ausgegeben).

Manuell: `.venv/bin/python ci/e2e/stack.py -- <kommando>` – das Kommando bekommt
`DJQWEN_E2E_URL`, `DJQWEN_E2E_PORT`, `DJQWEN_E2E_JELLYFIN_URL`, `DJQWEN_E2E_WORKDIR`.

## Swift-E2E (`ci/swift-e2e`)

Eigenes SwiftPM-Paket, dessen Target die **echten** App-Dateien per Symlink einbindet:
`APIClient.swift`, `Models.swift`, `JSONValue.swift`, `EventStream.swift` aus
`macapp/Sources/DjQwen/Core/`. Dazu kommt nur der Testtreiber `E2EMain.swift`, der mit
`APIClient` und `EventStream` echte Abläufe fährt (Suche, Play, Queue, Player-Befehle,
Bibliothek, lokale Playlists mit Sonderzeichen, YouTube-Download → Cache, Verlauf, Statistik,
„Frag DjQwen“, Einstellungen, Fehlerobjekte) und prüft, dass jede Antwort und jedes
WebSocket-Ereignis in die App-Modelle dekodiert.

Damit die Dateien unter Linux bauen, haben `APIClient.swift` und `EventStream.swift`
`#if canImport(FoundationNetworking)` (URLSession liegt unter Linux dort). Nicht unter Linux
testbar und deshalb per `#if canImport(AppKit)` ausgeklammert: **nur**
`APIClient.artwork(ref:size:)` (liefert `NSImage`). Die Artwork-Route selbst prüft `py-e2e`.
Für den Mac-Build ändert sich nichts. Nicht mitgebaut werden die übrigen Core-Dateien
(`SidecarManager`, `Keychain`, `ArtworkCache`, `Resources`, `AppConfig`) und alle Views – sie
hängen an AppKit/Security/SwiftUI.

## Swift-Builds und Speicher

Swift-Builds laufen mit `-j ${DJQWEN_CI_JOBS:-8}` unter `taskset` und nie parallel: `run.sh`
nimmt eine `flock`-Sperre (`/tmp/djqwen-ci-swift.lock`) und wartet zusätzlich, solange irgendein
fremder `swift-build`-Prozess läuft. Toolchain und xtool-Pfade sind per Umgebung änderbar
(siehe Kopf von `ci/run.sh`).

## Automatisch

- **Forgejo** (Quelle der Wahrheit): `.forgejo/workflows/ci.yml` – bei jedem Push und per Hand
  (`workflow_dispatch`, optional mit Release-Build) auf dem selbst gehosteten Runner mit Label
  `xtool`; der Job ruft nur `ci/run.sh` auf. Einrichtung des Runners: [runner/README.md](runner/README.md).
- **GitHub** (Spiegel): `.github/workflows/ci.yml` – nur `py-unit` und `py-e2e` auf `ubuntu-latest`.
