# DjQwen – Mac-App (SwiftUI)

Native macOS-App (macOS 14+, Swift 6 Tools, Sprachmodus 5) um den Python-Kern.
Die App startet den Kern als Sidecar, spricht mit ihm über HTTP + WebSocket
(`docs/REWRITE.md` §4/§5) und ist selbst nur UI + macOS-Integration.

## Bauen

```bash
cd macapp
swift build                 # Debug
swift run DjQwen            # Debug starten (Ressourcen werden neben dem Binary gefunden)
./bundle.sh                 # Release → build/DjQwen.app (ad-hoc signiert)
SIGN_IDENTITY="Developer ID Application: …" ./bundle.sh   # mit echter Signatur
open build/DjQwen.app
```

Voraussetzungen: Xcode 16 (oder Command Line Tools mit Swift 6), macOS 14.
`bundle.sh` rastert bei Bedarf Icons aus `Assets/musikbot-pink-mac.svg` (sips/iconutil)
und übernimmt neuere Bär-Sprites aus `../djqwen/baer_assets`.

### Kern finden

Standard: `~/DjQwen/.venv/bin/python -m djqwen serve --port 8765` mit Arbeitsverzeichnis
`~/DjQwen`. Änderbar unter *Einstellungen → Kern & Pfade* oder per Umgebungsvariable:

| Variable | Bedeutung |
|---|---|
| `DJQWEN_PYTHON` | Python-Interpreter |
| `DJQWEN_REPO` | Arbeitsverzeichnis des Kerns |
| `DJQWEN_PORT` | Port |
| `DJQWEN_TOKEN` | **nur Entwicklung:** an einen selbst gestarteten Kern mit diesem Token anhängen statt einen eigenen zu starten |

Log des Kerns: `~/Library/Logs/DjQwen/core.log` (bei > 10 MB → `core.log.1`).

## Architektur

```
Sources/DjQwen/
  App/DjQwenApp.swift        @main: Window (Hauptfenster), MenuBarExtra, Settings, Menübefehle; AppDelegate
  Core/
    Models.swift             Codable-Modelle nach §5 / model.py `to_json` (tolerant)
    JSONValue.swift          beliebiges JSON (extra, /settings, /stats, actions)
    APIClient.swift          async/await, Bearer-Token, alle Endpunkte aus §4
    EventStream.swift        WebSocket /api/v1/events?token=…, Auto-Reconnect (0,5 → 10 s), Ping alle 15 s
    SidecarManager.swift     Prozess starten/überwachen, Token, Secrets-Env, Health, Backoff, Shutdown
    Keychain.swift           Security.framework (generische Passwörter, Dienst com.gho.djqwen)
    AppConfig.swift          UserDefaults: Pfade, Port, Jellyfin-URL, LLM-Profile
    ArtworkCache.swift       Cover über /artwork/{ref} (Fallback artwork_url), NSCache
    Resources.swift          findet das SwiftPM-Ressourcen-Bundle in .app und bei swift run
  Store/AppStore.swift       @Observable, einzige Wahrheit der UI; Positions-Interpolation, Beat-Zähler
  System/
    NowPlayingController     MPNowPlayingInfoCenter + MPRemoteCommandCenter
    SleepBlocker             ProcessInfo.beginActivity während Wiedergabe
    KeyMonitor               Leertaste = Play/Pause (nicht in Textfeldern)
  Baer/BaerStageView.swift   nativer Bär (TimelineView), getaktet durch `beat`-Events
  Views/                     RootView (NavigationSplitView), PlayerBar, NowPlaying+Queue, Suche,
                             Bibliothek, Playlists, Verlauf/Statistik, Cache, Frag DjQwen, Menüleiste,
                             Settings/
  Resources/                 TrayIcon, CoverIcon, baer_{idle,cheer,jump,talk}.png, baer_club.jpg
```

Datenfluss: `SidecarManager` → (bereit) → `AppStore.connect` erzeugt `APIClient` + `EventStream`
→ Events aktualisieren den Store → SwiftUI-Views lesen nur aus dem Store. Befehle gehen als
`AppStore`-Methoden raus (optimistisch, Fehler als Toast); Player-Befehle liefern `state` zurück,
der sofort übernommen wird.

- **Position:** Anker (`position`-Event, 1 Hz) + Wanduhr; die UI fragt `store.position(at:)` in
  einer `TimelineView(.periodic …0,25 s)` ab.
- **Bär:** `beat` (bpm/phase/energy/drop, ~8 Hz) setzt Phase + Schlagzähler; die Bühne rechnet
  pro Frame (60 fps, nur bei Wiedergabe/Ansage) Wippen, Hüpfer, Lichtfarbe; `drop` → 1,6 s
  Jubeln (cheer/jump im Wechsel) + Blitz/Zoom; `dj.speaking` → Sprech-Pose + Untertitel.
- **Sidecar:** pro Start neues Zufalls-Token (`DJQWEN_TOKEN`); Health alle 5 s, 3 Fehler = hängt
  → beenden; Crash → Neustart nach 1/2/4/8/16/30 s, max. 6 Versuche (Zähler wird nach 60 s
  stabilem Lauf zurückgesetzt); App-Ende → SIGTERM, nach 2 s SIGKILL. PID wird gemerkt, damit ein
  verwaister Kern nach einem App-Absturz beim nächsten Start beendet wird.

### Tastatur

Leertaste Play/Pause · ⌘→ / ⌘← nächster/vorheriger Titel · ⇧⌘→ / ⇧⌘← ±10 s · ⌘↑ / ⌘↓ Lautstärke ·
⌘F Suche · ⌘1 Jetzt läuft · ⌘K Frag DjQwen · ⌥⌘S Zufall · ⌥⌘R Wiederholen · ⌥⌘D DJ-Modus · ⌘, Einstellungen

## Annahmen über den Kern (über §4/§5 hinaus)

Diese Punkte sind im Vertrag nicht (genau) festgelegt; die App verhält sich wie folgt und ist
tolerant, aber der Kern sollte sie erfüllen:

1. **CLI:** `python -m djqwen serve --port <p>`; `GET /healthz` antwortet 200 ohne Auth, sobald die API bereit ist.
2. **Env beim Start:** `DJQWEN_TOKEN`, `DJQWEN_PORT`, `DJQWEN_JELLYFIN_API_KEY`, `DJQWEN_LLM_API_KEY`
   und zusätzlich (nicht geheim, App ist Quelle der Wahrheit) `DJQWEN_JELLYFIN_URL`,
   `DJQWEN_LLM_BASE_URL`, `DJQWEN_LLM_MODEL`, `DJQWEN_LOG_DIR`. Env hat Vorrang vor der TOML.
3. **WebSocket** sendet direkt nach dem Verbinden ein `state`-Event; Nachrichten sind Text-Frames mit `Event.to_json()`.
4. **`/library/{artists,albums,playlists}`:** Liste (nacktes Array oder `{"items": [...], "total"}`)
   von Objekten `{id, name, artist?, year?, artwork_url?, track_count?, ref?}`.
   Künstler-Detail lädt `GET /library/albums?artist_id=<id>`.
5. **`/library/recent` / `random`:** Liste aus Tracks (`Track.to_json`) und/oder Alben;
   unterschieden über `type`/`kind` (`album`/`track`) oder das Vorhandensein von `ref` mit `:`.
6. **`/library/albums/{id}` / `/library/playlists/{id}`:** `{"album"|"playlist": {...}, "tracks": [Track]}`.
7. **Lokale Playlists:** `GET /playlists` → Liste `{name, count?, tracks?}`; `GET /playlists/{name}` →
   `{name, tracks: [Track]}`; `DELETE /playlists/{name}`; `DELETE /playlists/{name}/tracks/{ref}`.
   Abspielen einer Playlist = `POST /play` je Titel (erster `now`, Rest `end`).
8. **Cache:** `GET /cache` → `{"entries": [{ref, track?, title?, artist?, bytes, pinned, last_used?}], "total_bytes", "limit_bytes"}`.
9. **Verlauf:** `GET /history` → Liste `{track: Track, played_at}` (Unix-Sekunden).
   **Statistik:** `GET /stats` → beliebiges Objekt; Zahlen werden als Kacheln gezeigt
   (`*_seconds` als Stunden, `*_bytes` als Größe), Listen von `{name|title|track, count}` als Rangliste.
10. **`/settings`** (flach): `moderation_enabled` (bool), `moderation_every` (int, Ansage alle N
    Übergänge), `crossfade_seconds` (number), `cache_limit_bytes` (int). PATCH mit Teilobjekt.
11. **`/dj/ask`:** `actions` = Liste aus Strings oder `{tool|name|type, args|arguments|summary}`.
12. **`health`-Werte** dürfen `bool`, String (`"ok"`, `"disabled"`, Fehlertext) oder `{ok, detail}` sein.
13. **Refs in Pfaden** (`/artwork/{ref}`, `/cache/{ref}`, `/playlists/{name}/tracks/{ref}`): ein prozentkodiertes Pfadsegment – `:` bleibt, `/`, `?`, `#`, `%` werden kodiert. Der Server muss das Segment dekodieren.
14. **Queue:** `state.queue.items` enthält nur die *kommenden* Einträge (nicht den laufenden Titel);
    `POST /queue/{id}/move {"index"}` = Zielindex in der Liste *nach* dem Verschieben.
15. Fehlerantworten `{"error","code"}`; die Meldung wird dem Nutzer direkt angezeigt.

## Ungetestet – zuerst am Mac prüfen

Kompiliert fehlerfrei gegen das macOS-SDK (Xcode 27.2 via xtool auf Linux, debug + release, 03.12.2026) – aber **nie am Mac ausgefuehrt**. Reihenfolge zum Pruefen:

1. `swift build` – Compile-Fehler/Warnungen (insbes. Concurrency-Warnungen bei `MPRemoteCommandCenter`-Handlern,
   `Process.terminationHandler`, `Task.detached` mit `Process`; Typinferenz in den `LoadingView`-Closures).
2. Ressourcen: werden Tray-Icon und Bär-Sprites in `swift run` **und** in `build/DjQwen.app` gefunden?
   (`AppResources` sucht `DjQwen_DjQwen.bundle` in Contents/Resources, App-Root und neben dem Binary.)
3. Sidecar: Start, `healthz`, Token-Auth, Neustart nach `kill -9 <pid>`, kein Zombie nach ⌘Q,
   verwaister Kern nach App-Crash wird beim nächsten Start beendet.
4. WebSocket-Reconnect (Kern neu starten) und Ping-Erkennung toter Verbindungen.
5. Media-Tasten/Kontrollzentrum: Erscheint DjQwen als „Now Playing“-App, obwohl der Ton aus dem
   Python-Prozess kommt? (macOS zeigt u. U. nur Apps, die selbst Audio ausgeben – ggf. Kern-seitig
   lösen oder einen stummen AVAudioEngine-Trick nötig.)
6. Leertaste-Monitor: kein Verschlucken in Suchfeld/Chat/Einstellungen; Verhalten im MenuBarExtra.
7. ⌘←/⌘→ als Menü-Kürzel: verhindern in Textfeldern den Sprung an Zeilenanfang/-ende (bewusst wie Spotify).
8. Schlüsselbund-Abfrage bei ad-hoc-Signatur nach jedem Neubau (erwartet; mit Developer-ID weg).
9. Queue-Drag&Drop (`List.onMove`) und optimistisches Umsortieren vs. Server-Antwort.
10. `List(selection:)` in der Sidebar mit `SidebarItem?` + `.tag(...)`; `.id(selection)` am NavigationStack.
11. Bär-Animation: CPU-Last bei 60 fps (TimelineView pausiert ohne Wiedergabe), Posen-/Größenwirkung
    der unterschiedlich großen Sprites (idle 348×455, cheer 461×449 …), Drop-Timing.
12. Hell/Dunkel-Modus (Einstellung „Erscheinungsbild“, Standard dunkel) – Kontraste von Badges/Bubbles.
13. `SMAppService.mainApp` (Anmeldestart) funktioniert nur aus einer echten .app.
