# DjQwen

KI-DJ als Mac-App: Musik aus Jellyfin, fehlende Titel per yt-dlp in einen Dauer-Cache,
LLM-Moderation (OpenAI-kompatibel) mit Piper-Stimme, Steuerung über eine native SwiftUI-App.

Wiedergabe-, Misch- und Download-Bausteine stammen ursprünglich aus
[MusikBotMatrix](https://github.com/Lndr2501/musikbotmatrix) von Lndr2501
(Matrix-/Call-Layer entfernt, Datei-Cache statt flüchtiger Downloads, lokaler
Audio-Ausgang statt WebRTC).

## Stand (Rewrite, Branch `rewrite`)

Der Kern ist neu geschrieben (Architektur und Arbeitspakete: [docs/REWRITE.md](docs/REWRITE.md),
Produktziel: [PLAN.md](PLAN.md)). Der alte Code liegt unverändert unter `legacy/`.

| Teil | Stand |
|---|---|
| Audio-Engine, Playback (`djqwen/audio`, `djqwen/playback`) | fertig, getestet |
| Quellen & Bibliothek (`djqwen/sources`, `djqwen/library`) | fertig, getestet |
| DJ-Gehirn & Analyse (`djqwen/dj`, `djqwen/analysis`) | fertig, getestet |
| Kern, API, Config, CLI (`djqwen/app.py`, `djqwen/api`, `djqwen/config.py`, `djqwen/__main__.py`) | fertig, getestet (API- und Integrationstests) |
| Mac-App (`macapp/`) | geschrieben, **noch nie gegen das macOS-SDK gebaut** – siehe `macapp/README.md` |

## Setup

Voraussetzungen: Python 3.12, [uv](https://docs.astral.sh/uv/), FFmpeg-Bibliotheken (kommen mit
PyAV), PortAudio (macOS: in `sounddevice` enthalten; Linux: `libportaudio2`).

```bash
uv venv --python 3.12 && uv pip install -e ".[dev]"
.venv/bin/djqwen diag             # Abhängigkeiten, Audio, Jellyfin, LLM, Piper, Pfade
.venv/bin/pytest tests -q         # alle Tests (offline)
```

Optional: `uv pip install -e ".[voice]"` für eine eigene Piper-Installation.

## CI

```bash
ci/run.sh                    # alles: Python-Unit, E2E gegen echten Kern, Mac-Compile-Check, Swift-E2E
ci/run.sh py-unit py-e2e     # nur Python
```

Läuft bei jedem Push auf Forgejo (selbst gehosteter Runner, Label `xtool`), auf GitHub nur die
Python-Stufen. Details, Stufen und Runner-Einrichtung: [ci/README.md](ci/README.md).

## Starten

Normalerweise startet die Mac-App den Kern selbst (`python -m djqwen serve --port <p>`, Token und
Secrets per Umgebung). Von Hand:

```bash
DJQWEN_TOKEN=geheim .venv/bin/djqwen serve --port 8765          # API auf 127.0.0.1:8765
.venv/bin/djqwen serve --insecure --no-audio                     # Test: ohne Token, ohne Ton
.venv/bin/djqwen play "kavinsky nightcall"                       # Terminal-Test ohne App
curl -H "Authorization: Bearer geheim" localhost:8765/api/v1/state
```

## Konfiguration

Datei: `~/Library/Application Support/DjQwen/config.toml` (macOS) bzw.
`$XDG_CONFIG_HOME/djqwen/config.toml`, abweichend per `DJQWEN_CONFIG`. Umgebungsvariablen haben
Vorrang vor der Datei; die vier Laufzeit-Einstellungen (`moderation_enabled`, `moderation_every`,
`crossfade_seconds`, `cache_limit_bytes`) ändert die App per `PATCH /api/v1/settings`, sie liegen
in der Datenbank und gewinnen gegen beides.

```toml
[jellyfin]
url = "http://nas.local:8096"
api_key = "…"                 # besser: DJQWEN_JELLYFIN_API_KEY (die App nimmt den Schlüsselbund)
libraries = ["Musik"]

[llm]
base_url = "http://127.0.0.1:11434/v1"
model = "qwen2.5:14b"
persona = "Du bist DJ Kwen, locker, kurz, deutsch."

[[llm.profiles]]              # weitere Profile (das Env-/[llm]-Profil kommt zuerst)
name = "cloud"
base_url = "https://api.example.com/v1"
model = "…"

[tts]
voice = "~/.local/share/piper-voices/de_DE-thorsten-medium.onnx"

[audio]
crossfade_seconds = 6
device = ""                   # leer = Standardgerät

[files]
roots = ["~/Music"]

[cache]
limit_bytes = 21474836480     # 20 GiB
```

Wichtige Umgebungsvariablen: `DJQWEN_TOKEN`, `DJQWEN_PORT`, `DJQWEN_HOST`,
`DJQWEN_JELLYFIN_URL`, `DJQWEN_JELLYFIN_API_KEY`, `DJQWEN_LLM_BASE_URL`, `DJQWEN_LLM_MODEL`,
`DJQWEN_LLM_API_KEY`, `DJQWEN_PIPER_VOICE`, `DJQWEN_FILE_ROOTS` (kommagetrennt),
`DJQWEN_DATA_DIR`, `DJQWEN_CACHE_DIR`, `DJQWEN_LOG_DIR`, `DJQWEN_ALLOWED_ORIGINS`.
Secrets erscheinen nie in Logs, `diag` oder `/settings`.

Pfade (macOS): Daten `~/Library/Application Support/DjQwen` (`library.db`), Cache
`~/Library/Caches/DjQwen` (`audio/`, `artwork/`), Logs `~/Library/Logs/DjQwen`
(`djqwen-core.log`; `core.log` schreibt die App aus stderr).

## Architektur (Kurzfassung)

```
Swift-App ──HTTP/WS (Bearer)──▶ api/ ──▶ app.Core ──▶ PlayerController ──▶ Engine ──▶ PortAudio
                                            │             │   ▲ PcmTap      │
                                            │             │   └─ BeatAnalyzer ─▶ Event "beat" (~8 Hz)
                                            │             ├─▶ Resolver (Jellyfin → Cache → YouTube)
                                            │             ├─▶ Moderator (LLM + Templates → Piper)
                                            │             └─▶ DJ-Modus (RadioProvider)
                                            ├─▶ Bibliothek (SQLite: Verlauf, Playlists, Cache, Settings, Queue)
                                            └─▶ EventBus ──▶ WebSocket-Clients (begrenzte Schlange je Client)
```

- **Engine** (eigener Mixer-Thread, Ringpuffer, Crossfade, Ducking, Limiter) meldet `engine.*`
  thread-sicher an den **Controller**; der übersetzt in UI-Ereignisse (`state`, `track`, …).
- **Core** verdrahtet alles: Health-Prüfung (audio/jellyfin/llm/tts), Verlauf bei Titelende/Skip,
  Jellyfin-Play-Reporting, Download-Fortschritt, Queue-Persistenz (Neustart = pausiert mit Queue),
  „Frag DjQwen“ über `PlayerCommands`. Fehlt Jellyfin, LLM, Piper oder ein Audiogerät, läuft der
  Rest weiter – das Fehlende steht im Health-Status.
- **API v1** (aiohttp): REST unter `/api/v1`, WebSocket `/api/v1/events`, `GET /healthz` ohne Auth.
  Nur 127.0.0.1, Bearer-Token, keine CORS-Header, Browser-`Origin` wird abgelehnt.
  Endpunkte und Formate: [docs/REWRITE.md](docs/REWRITE.md) §4/§5.
