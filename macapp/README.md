# DjQwen – Mac-App (SwiftUI)

macOS 14+, Swift 6 Tools (Sprachmodus 5). Startet den Kern als Sidecar und ist selbst nur UI +
macOS-Integration; alles Fachliche liegt im Kern.

```bash
cd macapp
swift build && swift run DjQwen  # Debug (Kern: ~/DjQwen/.venv/bin/python -m djqwen serve)
./bundle.sh                      # Release → build/DjQwen.app (ad-hoc; SIGN_IDENTITY=… für echte Signatur)
```

Unter Linux nur Compile-Check (`ci/run.sh mac-build`) und Kernklassen gegen echten Kern
(`ci/run.sh swift-e2e`). Kernpfade/Port per Einstellungen oder `DJQWEN_PYTHON`, `DJQWEN_REPO`,
`DJQWEN_PORT` (siehe `SidecarManager.swift`).

## Am Mac von Hand prüfen (nie ausgeführt, nur kompiliert)

1. Ressourcen (Tray-Icon, Bär-Sprites) in `swift run` **und** in `build/DjQwen.app`.
2. Sidecar: Start, Token-Auth, Neustart nach `kill -9`, kein Zombie nach ⌘Q, verwaister Kern nach
   App-Crash wird beim nächsten Start beendet.
3. WebSocket-Reconnect nach Kern-Neustart; Ping erkennt tote Verbindungen.
4. Now Playing/Media-Tasten: erscheint DjQwen, obwohl der Ton aus dem Python-Prozess kommt?
   (sonst Kern-seitig lösen oder stummer AVAudioEngine-Trick)
5. Leertaste und ⌘←/⌘→ in Textfeldern (Suche, Chat, Einstellungen, MenuBarExtra).
6. Schlüsselbund-Abfrage nach jedem Neubau bei ad-hoc-Signatur (erwartet).
7. Queue-Drag&Drop gegen die Server-Antwort; Sidebar-Auswahl.
8. Bär: CPU-Last bei 60 fps, Posen der unterschiedlich großen Sprites, Drop-Timing.
9. Hell/Dunkel-Kontraste; `SMAppService.mainApp` (Anmeldestart) nur aus echter .app.
