# DjQwen Rewrite – Architektur & Arbeitspakete

Stand 02.12.2026 · Branch `rewrite` · Ausgangsstand: `main` (= Forgejo `Gabriel/DjQwen` @ 0889045)

Der alte Code liegt unveraendert unter `legacy/` (Python-Kern `legacy/djqwen`, Tests
`legacy/tests`, Swift-App `legacy/macapp`) und ist **Referenz**: Funktionen, die dort
funktionieren (Crossfade, Piper, yt-dlp-Kniffe, Jellyfin-Auth, Bär-Beat-Erkennung, Moderations-
texte), werden portiert und verbessert, nicht ignoriert. Produktziel und Features: `PLAN.md`.

## 1. Ziele des Rewrites

1. **Saubere Schichten statt Gott-Klasse.** `legacy/djqwen/player.py` (921 Zeilen) mischt Mix-Loop,
   Queue, Video, Bär, Ansagen, Zurufe. Neu: Engine (Echtzeit-Audio) · Controller (Logik) · DJ · Quellen.
2. **Ein Nutzer, eine Mac-App.** Alle Matrix-Reste fallen weg: Publikum/Gesichter, `requester`,
   Favoriten pro Nutzer, Hub mit mehreren Sinks, Video-Pipeline, `web.py`/`webauth.py`.
3. **Sample-genaue, glitch-freie Wiedergabe.** Pull-Modell: der PortAudio-Callback zieht aus
   einem Ringpuffer, ein Mixer-Thread fuellt ihn. Position = gezaehlte Samples, nicht Wanduhr.
4. **Bessere DJ-Logik.** Lautheitsangleichung, stille-bewusster Equal-Power-Crossfade,
   Ducking unter der Stimme, Limiter (Lautstaerke bis 300 %), Vorladen, DJ-Modus mit
   History-bewusster Auswahl, LLM-Moderation mit Template-Notpfad, „Frag DjQwen“ per Tool-Calls.
5. **Jellyfin zuerst.** Gemeinsames `Source`-Protokoll; Resolver: Jellyfin → Cache → YouTube.
6. **Neue native UI.** SwiftUI-App komplett neu; Bär wird nativ animiert (Python liefert nur Beat-Events).
7. **Sicher lokal.** API nur auf 127.0.0.1, Bearer-Token, keine CORS-Wildcard; Secrets aus dem
   Schlüsselbund (die App reicht sie als Env an den Sidecar).

## 2. Paketstruktur & Besitz

Jedes Arbeitspaket (WP) **besitzt** seine Verzeichnisse und aendert nichts ausserhalb davon –
ausser es steht hier. `djqwen/model.py` ist der gemeinsame Vertrag (nur erweitern, siehe Kopf).

| Pfad | Inhalt | WP |
|---|---|---|
| `djqwen/model.py` | Datentypen, Protokolle, Event-Typen | Vertrag (alle lesen) |
| `djqwen/audio/` | `decoder.py` (PyAV → PCM 48k f32, Seek, Stille-Erkennung), `engine.py` (Decks, Mixer-Thread, Ringpuffer, Crossfade, Ducking, Limiter, Lautheit), `output.py` (sounddevice + `NullOutput`) | WP1 |
| `djqwen/playback/` | `controller.py` (PlayerController: Zustandsautomat, Befehle, Vorladen, Narrator-Aufruf, DJ-Nachschub), `queue.py` (Queue + History, Shuffle/Repeat, Reorder) | WP1 |
| `djqwen/sources/` | `jellyfin.py`, `youtube.py` (yt-dlp), `files.py`, `resolver.py` (Kette + Match-Scoring) | WP2 |
| `djqwen/library/` | `db.py` (SQLite + Migrationen), `cache.py` (Dauer-Cache LRU/Pin), `history.py`, `playlists.py`, `stats.py` | WP2 |
| `djqwen/dj/` | `llm.py` (OpenAI-kompatibel, Tools, Timeout/Retry), `tts.py` (Piper), `moderator.py` (Narrator-Impl.: LLM + Templates), `templates.py`, `radio.py` (NextTrackProvider/DJ-Modus), `assistant.py` („Frag DjQwen“: Chat → Tool-Calls) | WP3 |
| `djqwen/analysis/` | `beat.py` (BPM/Phase/Energie/Drop aus PCM, Port von `legacy/djqwen/baer.py:Beat`), `loudness.py` (LUFS-Schaetzung) | WP3 |
| `djqwen/config.py`, `djqwen/app.py`, `djqwen/__main__.py`, `djqwen/api/` | Konfiguration (TOML + Env), Assembly, CLI, HTTP/WS-API | WP5 |
| `macapp/` | SwiftUI-App komplett neu | WP4 |
| `tests/<paket>/` | Tests je Paket (`tests/audio/`, `tests/sources/` …) | jeweiliges WP |
| `pyproject.toml` | Abhaengigkeiten | WP5; andere WPs schreiben benoetigte Deps in ihren Abschlussbericht |

Jedes Paket bekommt eine eigene Settings-Dataclass (z. B. `audio.engine.EngineSettings`) mit
sinnvollen Defaults; **nur WP5** liest Config/Env und baut daraus die Settings. Pakete lesen keine
Umgebungsvariablen und importieren sich nicht quer – ausser ueber `djqwen.model`.
Erlaubte Ausnahme: `dj/` darf `analysis/` importieren; `playback/` darf `audio/` importieren.

## 3. Laufzeit-Modell

```
Swift-App ──HTTP/WS (Bearer)──▶ api/ ──▶ app.Core ──▶ PlayerController ──▶ Engine ──▶ Output (PortAudio)
                                            │              │   ▲ PcmTap        │
                                            │              │   └── analysis.Beat ─▶ Event "beat"
                                            │              ├─▶ Materializer = Resolver/Cache/Sources
                                            │              ├─▶ Narrator (dj.moderator → llm + tts)
                                            │              └─▶ NextTrackProvider (dj.radio)
                                            └─▶ EventBus ──▶ WS-Clients
```

- **asyncio** fuer alles ausser Audio. **Engine** hat einen eigenen Mixer-Thread; Befehle gehen
  ueber eine thread-sichere Befehls-Queue, Ereignisse ueber `EventSink` (thread-sicher, Core
  leitet per `loop.call_soon_threadsafe` weiter). Dekodieren im Mixer-Thread oder je Deck in
  einem Decoder-Thread – nie im PortAudio-Callback.
- **Engine-API (WP1, verbindlich fuer WP5):**
  `Engine(settings, output, events: EventSink, tap: PcmTap | None)`;
  `start()`, `close()`; `load(playable, *, start_at=0.0, fade_in=0.0) -> deck_id` (sofort spielen,
  harter oder kurzer Schnitt), `queue_next(playable)` (fuer automatischen Crossfade am Ende),
  `crossfade_now(seconds=None)`, `pause(fade=0.15)`, `resume(fade=0.15)`, `stop(fade=0.4)`,
  `seek(seconds)`, `set_volume(percent 0..300)`, `say(clip: VoiceClip, duck_db=-10)`,
  Eigenschaften `position`, `duration`, `state`. Engine meldet ueber Events intern an den
  Controller: `engine.track_started`, `engine.track_ending` (Restzeit ≤ Crossfade + Vorlauf →
  Controller liefert Nachfolger), `engine.track_finished`, `engine.error` (Namespace `engine.*`
  ist intern und geht NICHT an die UI – der Controller uebersetzt in `track`/`state`/`error`).
- **PlayerController-API (WP1, verbindlich fuer WP5):** async-Methoden `play_now(track)`,
  `play_next(track)`, `enqueue(tracks, origin)`, `remove(item_id)`, `move(item_id, index)`,
  `clear_queue()`, `next()`, `previous()` (> 3 s: an Anfang springen), `toggle()`, `pause()`,
  `resume()`, `stop()`, `seek(s)`, `set_volume(p)`, `set_shuffle(bool)`, `set_repeat(RepeatMode)`,
  `set_dj_mode(bool)`; `snapshot() -> dict` (Format §5 `state`). Konstruktor bekommt
  `engine, materializer, narrator | None, next_provider | None, events: EventSink, settings`.

## 4. HTTP-API v1 (WP5 implementiert, WP4 konsumiert)

Basis `http://127.0.0.1:<port>/api/v1`, Header `Authorization: Bearer <token>` (Token aus Env
`DJQWEN_TOKEN`; ohne Token startet der Kern nur mit `--insecure` fuer Tests). JSON rein/raus,
Fehler: `{"error": "...", "code": "..."}` mit 4xx/5xx. `GET /healthz` ohne Auth.

| Methode & Pfad | Body / Query | Antwort |
|---|---|---|
| `GET /state` | – | `state`-Objekt (§5) |
| `POST /player/{play,pause,toggle,next,previous,stop}` | – | `state` |
| `POST /player/seek` | `{"position": s}` | `state` |
| `POST /player/volume` | `{"volume": 0..300}` | `state` |
| `POST /player/mode` | `{"shuffle"?: bool, "repeat"?: "off|one|all", "dj_mode"?: bool}` | `state` |
| `POST /play` | `{"ref"?: str, "query"?: str, "when": "now|next|end"}` | `{"item": QueueItem}` |
| `GET /search` | `?q=&source=all|jellyfin|youtube&limit=` | `{"results": {"jellyfin": [Track], "youtube": [Track]}}` |
| `GET /queue` · `DELETE /queue` · `DELETE /queue/{id}` · `POST /queue/{id}/move {"index"}` | | `queue`-Objekt |
| `GET /library/{artists,albums,playlists,recent,random}` · `GET /library/albums/{id}` · `GET /library/playlists/{id}` | `?limit=&offset=` | Listen (Jellyfin) |
| `GET /playlists` · `POST /playlists {"name"}` · `POST /playlists/{name}/tracks {"ref"}` · `DELETE …` | | lokale DjQwen-Playlists |
| `GET /cache` · `POST /cache/{ref}/pin {"pinned"}` · `DELETE /cache/{ref}` | | Cache-Eintraege + Groesse |
| `GET /history?limit=` · `GET /stats` | | Verlauf / Statistik |
| `POST /dj/ask` | `{"text"}` | `{"reply", "actions": [...]}` (+ Event `dj_message`) |
| `GET /artwork/{ref}` | `?size=` | Bild (proxied/gecacht, Jellyfin braucht Key) |
| `GET /settings` · `PATCH /settings` | nicht-geheime Einstellungen | Settings-Objekt |
| `GET /events` (WebSocket) | Token als Query `?token=` erlaubt | Strom von `Event.to_json()` |

## 5. Event-/State-Formate

- `state`: `{"state": "stopped|loading|playing|paused", "track": Track|null, "queue_item_id",
  "position", "duration", "volume", "shuffle", "repeat", "dj_mode", "queue": {"items": [QueueItem],
  "history_len"}, "health": {"audio","jellyfin","llm","tts"}, "dj": {"speaking","text"},
  "bpm", "cache_bytes"}`
- `position`: `{"position", "duration"}` · `track`: `{"track", "queue_item_id"}`
- `beat`: `{"bpm", "phase" (0..1 im aktuellen Schlag), "energy" (0..1), "drop": bool}`
- `dj`: `{"speaking", "text", "kind"}` · `dj_message`: `{"role": "assistant", "text"}`
- `download`: `{"ref", "progress", "state", "error"?}` · `health`: wie `state.health` · `error`: `{"message","where"}`
- Track-JSON = `Track.to_json()`, QueueItem-JSON = `QueueItem.to_json()`.

### 5a. Umsetzung WP5 – Praezisierungen und Abweichungen (Stand 03.12.2026)

Alle Endpunkte aus §4 sowie die Annahmen 1–15 aus `macapp/README.md` sind umgesetzt. Was der
Plan offen liess bzw. wo die Umsetzung abweicht:

- **Zusaetzliche Endpunkte** (aus den App-Annahmen): `GET /playlists/{name}`,
  `DELETE /playlists/{name}`, `DELETE /playlists/{name}/tracks/{ref}`,
  `GET /library/albums?artist_id=`. Lokale Playlists werden ueber den **Namen** adressiert.
- **Listen** kommen als `{"items": [...]}` (`/library/*`, `/playlists`, `/history`); Browse-Zeilen
  tragen zusaetzlich `ref` (`jellyfin:<id>`) und `type` (`artist|album|playlist`), Titel in
  `recent`/`random` `type: "track"`. `total` wird nicht geliefert (Jellyfin-Gesamtzahl unbekannt).
- **Suche:** `results` hat immer `jellyfin` und `youtube`; mit konfigurierten `file_roots`
  zusaetzlich `file`. Eine ausgefallene Quelle liefert `[]`, nie 5xx.
- **`health`-Werte** sind Objekte `{"ok": true|false|null, "detail": "..."}`
  (`null` = nicht konfiguriert/aus). Das Event `health` kommt nur bei Aenderung; LLM wird beim Start
  und dann alle 5 min per Mini-Anfrage geprueft (sonst aus dem Ergebnis echter Aufrufe).
- **Player-Befehle blockieren nicht:** `POST /play`, `/player/next|previous|play|toggle` und
  `dj_mode` warten hoechstens ~0,3 s; dauert das Beschaffen laenger (Download), antwortet die API
  mit dem aktuellen Zustand (`loading`) und der Rest kommt per Event. Fehler danach -> Event `error`.
- **`/history`-Eintraege** enthalten zusaetzlich `seconds` und `skipped`. Skip = Nutzer hat
  den Titel per next/previous/stop/play-now abgeloest; natuerliches Ende zaehlt als ganz gehoert.
- **`/stats`** liefert `total_plays`, `total_skips`, `unique_tracks`, `listened_seconds`,
  `cache_bytes`, `first_play`, `last_play`, `top_artists`/`top_tracks`/`most_skipped`
  (`{name|title, count}`).
- **`/settings`** enthaelt genau die vier Laufzeit-Schluessel (Annahme 10); unbekannte
  Schluessel -> 400 `unknown_setting`, ungueltige Werte -> 400 `bad_value`. Gespeichert in der
  DB-Tabelle `settings`, gewinnen gegen TOML/Env.
- **Sicherheit:** Anfragen mit `Origin`-Kopf werden mit 403 `origin_forbidden` abgelehnt (die App
  sendet keinen; Ausnahmen per `DJQWEN_ALLOWED_ORIGINS`). Bei Loopback-Bindung wird zusaetzlich ein
  fremder `Host` abgelehnt (DNS-Rebinding). `?token=` gilt nur fuer `/api/v1/events`.
- **WebSocket:** pro Client Schlange mit 256 Plaetzen; `position`/`beat` werden zusammengefasst
  (nur das neueste liegt an), bei Ueberlauf fallen zuerst diese, dann die aeltesten anderen
  Ereignisse. Haengt ein Client > 5 s beim Senden, wird er getrennt.
- **Queue-Persistenz:** `queue_state` (aktueller Titel vorn + kommende, Shuffle/Repeat/DJ-Modus,
  Lautstaerke). Beim Start pausiert wiederhergestellt (`stopped`, Queue gefuellt); die Position
  im Titel wird **nicht** wiederhergestellt (Controller hat kein `start_at` fuer `play`).
- **DJ-Modus-Kaltstart:** `RadioProvider` braucht eine Saat. Ohne Session-Historie nimmt der Core
  den gespeicherten Verlauf, findet das Radio dann nichts, kommen Jellyfin-Zufallstitel
  (`app.RadioWithFallback`).
- **Artwork:** `/artwork/{ref}` liefert immer JPEG (`?size=` = laengste Kante), Cache unter
  `<cache_dir>/artwork`. Fehlt ein Cover: 404 `no_artwork`.
- **`artwork_url` kann relativ sein (Review-Fix):** Jellyfin-Titel/-Browse-Zeilen tragen
  `artwork_url = "/api/v1/artwork/jellyfin:<id>"` statt einer Jellyfin-URL mit `ApiKey`.
  Clients loesen relative `artwork_url` **gegen die API-Basis** (Schema/Host/Port des Kerns) auf
  und senden das Token wie bei jedem API-Aufruf (`Authorization: Bearer`). Absolute
  `http(s)`-URLs (YouTube-Thumbnails) bleiben unveraendert. Bestehende Datenbanken werden per
  Wanderung 2 bereinigt (Track-Payloads, gespeicherte Queue).
- **Kein Jellyfin-Schluessel nach aussen:** Streams oeffnet PyAV mit Auth-Koepfen
  (`Playable.headers` -> FFmpeg-Option `headers`), die Stream-URL enthaelt keinen Schluessel.
  Zusaetzlich schwaerzt `djqwen.redact` `api_key=`/`ApiKey=`/`token=`/`X-Emby-Token:`/`Token="…"`
  in allen Logzeilen (Formatter) und in `error`/`download`-Ereignissen (EventBus).
- **Lokale Dateien nur aus freigegebenen Ordnern (Review-Fix):** `file:`-Verweise, absolute
  Pfade in `/play` und `/artwork/file:…` funktionieren nur fuer Dateien unter `file_roots`
  (TOML `[files] roots` bzw. `DJQWEN_FILE_ROOTS`) oder dem Audio-Cache; geprueft wird der echte
  Pfad (Symlinks/`..` aufgeloest). Ohne `file_roots` sind keine lokalen Dateien abspielbar. Eine
  kuenftige Drag&Drop-Funktion der App muss den Ordner zuerst als Wurzel freigeben (Einstellungen
  -> `file_roots`), statt beliebige Pfade zu schicken.
- **Zahlen in Anfragen** muessen endlich sein (`NaN`/`Infinity` -> 400 `bad_request`).
- **Logs:** stderr + `<log_dir>/djqwen-core.log` (rotierend); `core.log` gehoert der App.
- **CLI:** `djqwen serve` verweigert ohne `DJQWEN_TOKEN` den Start (Exit 2), ausser `--insecure`.
  Der CLI-Einstieg setzt `OPENBLAS_NUM_THREADS=1` (sonst Spin-Wait-CPU-Last auf Mehrkernrechnern).

## 6. Qualitaetsregeln (alle WPs)

- Python 3.12, Typannotationen, deutsche Kommentare/Docstrings wie im Bestand, ASCII-Umlaute
  in Bezeichnern vermeiden. Keine globalen Zustaende; alles injizierbar.
- Tests mit pytest/pytest-asyncio, **offline** (keine echten Netzwerkzugriffe – Jellyfin/LLM per
  aiohttp-Testserver, yt-dlp gemockt; Audio mit `NullOutput` und synthetischen Toenen/ffmpeg-
  erzeugten Dateien via PyAV). `uv run pytest tests/<paket>` muss gruen sein.
- Keine stillen Fehler: Exceptions in Hintergrund-Tasks/Threads werden geloggt und als Event
  gemeldet; nichts darf zu Absturz oder Stille fuehren (PLAN.md Prinzip 3).
- Commit(s) auf dem eigenen Branch mit aussagekraeftiger Nachricht; kein Push noetig.

## 7. Arbeitspakete

- **WP1 Audio-Engine & Playback** – `audio/`, `playback/`, `tests/audio`, `tests/playback`.
- **WP2 Quellen & Bibliothek** – `sources/`, `library/`, `tests/sources`, `tests/library`.
- **WP3 DJ-Gehirn & Analyse** – `dj/`, `analysis/`, `tests/dj`, `tests/analysis`.
- **WP4 Mac-App (SwiftUI, neue UI)** – `macapp/` komplett neu.
- **WP5 Assembly, API, Config, CLI** – nach WP1–3; Integrationstests `tests/api`, `tests/integration`.
- **Review** – unabhaengiger Review des Gesamtstands, danach Fixes.
