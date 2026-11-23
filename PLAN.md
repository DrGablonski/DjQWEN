# DjQwen – Plan

**Ziel:** Der DJ aus [MusikBotMatrix](https://github.com/Lndr2501/musikbotmatrix) (dem „Bär-DJ“, dessen Stimme laut README „DJ Quenn“ → „DJ Kwen“ gesprochen wird) läuft nicht mehr als Matrix-Bot in einem Call, sondern als **Mac-App mit GUI + Menüleisten-Icon**. Die Musik kommt primär aus dem **Jellyfin** auf dem Homelab; was dort fehlt, lädt ein **yt-dlp-Cache** auf dem Mac nach. Der DJ („DjQwen“) ist mit einer **OpenAI-kompatiblen API** verbunden und moderiert/ansagt mit der lokalen **Piper-Stimme** (genau die, die auf dem Mac schon als `tts` eingerichtet ist).

## Was das Vorbild heute tut (kurz analysiert)

MusikBotMatrix ist Python/asyncio (~8.1 kLOC) und läuft im Docker-Container:

| Modul | Macht heute | Für DjQwen |
|---|---|---|
| `matrix.py`, `calls.py`, `elementcall.py`, `hub.py` | Matrix-Login, Sync, E2EE, klassische Calls (aiortc-Mesh) + Element Call/LiveKit | **entfällt komplett** (keine Abhängigkeiten `diddy-bot`, `aiortc`, `livekit` mehr) |
| `commands.py`, `bot.py` | Chat-Kommandos (`!play`, `!queue`, …), Orchestrierung | Logik bleibt, Eingang wird **App-UI statt Chat** |
| `player.py` (991 Z.), `media.py` | Mix-Loop: Dekodieren (PyAV), Lautstärke, Crossfade, Fade-Regler; Audio 48 kHz Stereo | **übernehmen**, Ausgang statt WebRTC-Tracks → lokale Lautsprecher |
| `ytdl.py` | yt-dlp-Download, Datei nur flüchtig in `/data/tmp` | **übernehmen + ändern**: dauerhafter **Cache-Ordner** auf dem Mac |
| `store.py` | SQLite: Queue, Playlists, Favoriten, Metadaten | **übernehmen** |
| `media.py::radio`-Mediathek | Lokaler MP3-Ordner `radio/` | wird durch **Jellyfin-Bibliothek** ersetzt/ergänzt |
| `baer.py` + `tools/baer3d` | Bär-DJ-Video (getaktete Tanz-Loops, LED-Pult, Equalizer-Wand), CPU-rendert 480p/24fps | **optional** als Visual im App-Fenster (später eigenes Paket `baer-qwen`) |
| `ansage.py`, `moderation.py` | Moderation zwischen Titeln: ** zufällig zusammengesetzte Template-Texte** + Piper-TTS | **das wird die KI**: Texte kommen von der LLM (OpenAI-kompatibel), Piper bleibt die Stimme |
| `web.py`, `webauth.py`, `static/` | aiohttp-Dashboard (Queue, Suche, Playlists, Fade-Regler) | bleibt als **lokale UI** erhalten und wird in die App eingebettet |
| `publikum.py` | Call-Teilnehmer als Avatare im Video | entfällt (kein Call) – evtl. später „Wer hört zu“ |

## Neue Architektur auf dem Mac

```
┌─────────────────────────────  DjQwen.app (macOS)  ─────────────────────────────┐
│  GUI-Fenster (WebView: lokales Dashboard)   Menüleisten-Icon (Tray)            │
│  Now-Playing · Queue · Suche · Playlists    Play/Pause/Skip · „Frag DjQwen“    │
│  optional: Bär-Visual                       Autostart (Login-Item)             │
└───────────────▲──────────────────────────────────────────▲─────────────────────┘
                │ REST + WebSocket (nur localhost)          │
┌───────────────┴──────────────────────────────────────────┴─────────────────────┐
│  Core (Python 3.12, asyncio)  –  portiert aus musikbot                          │
│                                                                                  │
│  player.py   Mix-Loop, Crossfade, Lautstärke   → sounddevice (48 kHz Stereo)     │
│  queue/store SQLite (Queue, Playlists, History, Cache-Index, Settings)           │
│  jellyfin.py NEU  ·  llm.py NEU  ·  tts.py (Piper)  ·  ytdl.py (mit Cache)      │
│  resolver.py NEU  ·  baer.py (optional)  ·  web.py (Dashboard + WS-API)          │
└──────┬──────────────────────────┬───────────────────────────┬───────────────────┘
       │ REST/Stream              │ OpenAI /chat/completions  │ Piper (lokal)
  ┌────▼─────┐              ┌─────▼──────────┐         ┌──────▼──────┐
  │ Jellyfin │              │ meine AIs      │         │ de_DE-      │
  │ (Homelab)│              │ base_url+Key,  │         │ thorsten-   │
  └──────────┘              │ mehrere Profile│         │ medium      │
                            └────────────────┘         └─────────────┘
```

### 1. Wiedergabe lokal statt Call (`player.py` anpassen)
- Der bewährte Mix-Loop (Dekodieren → Gain → Crossfade, ein Loop unabhängig von Peer-Zahl) bleibt.
- Ausgang: `sounddevice` (PortAudio) statt `aiortc`-`MediaStreamTrack`s; 48 kHz Stereo bleibt.
- `IAudioPowerAssertion`/`caffeinate`-Trick gegen Mac-Sleep während Wiedergabe.
- Crossfade, Fade-In, „sanft stoppen“, Volume 0–300 % wandern 1:1 mit.

### 2. `jellyfin.py` (neu) – die Bibliothek
- Konfiguration: Server-URL, API-Key, Musik-Bibliothek (Ordner-Auswahl).
- REST: Suche (Artist/Album/Track), Alben, Playlists, „Zuletzt hinzugefügt“, „Häufig gespielt“, Radioplaylist/Autoplay aus Jellyfin-Playlists.
- Wiedergabe: Direct-Stream-URL mit `api_key`; Transcoding nur wenn nötig (Jellyfin kann's).
- Play-Count/„Recently Played“ zurückschreiben (`/Sessions/Playing`), damit Statik und „AI weiß, was läuft“ funktionieren.
- Fällt ein Titel durch (nicht gefunden, nur auf YouTube …) → Resolver (siehe 3).

### 3. `resolver.py` + `ytdl.py` – YouTube als Zweitquelle mit Cache
- Suchanfrage → erst Jellyfin, dann `yt-dlp` (Bestätigung/Quelle zeigt die App an).
- **Anderes Speichermodell als das Vorbild:** Dort wird jede Datei nach dem Play gelöscht. DjQwen speichert dauerhaft in `~/Library/Caches/DjQwen/` mit Cache-Index in SQLite (Titel, Quelle, Datum, Größe).
- Cache-Regeln: LRU nach Alter/Größe (Default z. B. 20 GB), in den Einstellungen adjustable; „Behalten“-Flag pro Song.
- yt-dlp-Konfig aus dem Vorbild bleibt: `YTDLP_PLAYER_CLIENT` (tv/android), Cookie-Datei gegen Bot-Walls.
- Optional später: „Download in den Jellyfin-Musikordner hochladen“-Button (bewusst nicht im Default – entschieden: Lokal-Cache).

### 4. `llm.py` (neu) – DjQwen als KI-DJ
- OpenAI-kompatible Basis: `base_url`, `model`, `api_key` – **mehrere Profile** (z. B. Heimserver-Qwen, Cloud-Modell), umschaltbar als „DJ-Persona“.
- Einsatzorte:
  1. **Moderation** ( ersetzt `moderation.py`'s Zufallstexte): Ansagen zwischen/beginnend über Titel – aus Kontext (Titel, Interpret, Playlist, Uhrzeit, Stimmung, Play-History, „was der Nutzer grade gefragt hat“).
  2. **Natürliche Steuerung**: „spiel was Ruhiges“, „mehr 90er“, „den letzten nochmal“ → Tool-Call auf `play/query/queue/volume/…`; die App hat dafür ein Eingabefeld („Frag DjQwen“) und das Menüleisten-Icon ebenso.
  3. **Autoplay/DJ-Laune**: bei leerer Queue schlägt die KI aus Jellyfin-Suche + History passende nächste Titel vor.
- Robustheit: Timeout/Fallback auf die alten Template-Texte, damit ohne erreichbare API nie Stille oder Absturz entsteht.

### 5. `tts.py` (aus `ansage.py`) – die Stimme
- Piper bleibt wie im Vorbild; auf dem Mac ist `de_DE-thorsten-medium` schon installiert (gleicher Befehl `tts`).
- Gesprochen wird über den selben Audio-Ausgabekanal wie die Musik, mit Ducking (Musik leiser) – wie im Vorbild.
- `DJ_NAME` = „DjQwen“, Aussprache via `DJ_NAME_SPOKEN` („DJ Kwen“).

### 6. `baer.py` (optional, Phase später) – Visual im Fenster
- Erster Stand: Cover-Art + simpler Moving-Spektrum-Visualisierer (Audio-Analyse ist schon im Player: Lautheit/Bass/Beat-Erkennung).
- Später: die vorgerenderten Bär-Loops aus `tools/baer3d` (Blender-Pipeline existiert, sogar mit Hinweis auf `baer-qwen`-Paket). Läuft im Vorbild mit ~25 % eines Kerns bei 480p/24fps.
- Kein Pflichtbestandteil: DjQwen funktioniert komplett ohne Video – auf dem Mac braucht niemand einen Stream-Bild.

### 7. App-Hülle (GUI + Menüleiste)
- Kern bleibt der aiohttp-Server (nur auf `127.0.0.1`, Token-Auth wie `webauth.py`); Dashboard `static/` wird übernommen.
- **Menüleisten-Icon**: Now Playing (Titel, Cover), Play/Pause/Skip/Volume, „Frag DjQwen“-Feld, Einstellungen – immer sichtbar.
- **Fenster**: volles Dashboard (Queue ziehen, Suche „jetzt/als Nächstes/hinten an“, Playlists, Favoriten, Jellyfin-Durchsuchen, Cache-Verwaltung, KI-Profile, Fade-Regler).
- Technik-Vorschlag: **Tauri 2** (Rust, klein, echtes Tray-Icon + Fenster mit WKWebView auf das bestehende Dashboard) mit dem Python-Core als **Sidecar-Prozess** (startet/stoppt mit der App, Autostart via Login-Item).
  - Alternative, wenn uns Rust zu viel ist: gleiche WebView-Idee, aber nur `pystray`/`py2app` – schneller gebaut, weniger „nativ“.

## Meilensteine

| # | Inhalt | Ergebnis |
|---|---|---|
| **M0** | Repo aufsetzen (dieses leere Repo!), Python-3.12-venv, Core-Gerüst, Code aus dem Vorbild herüberziehen, aiortc/livekit/diddy rauswerfen | `pip install -e .` + `djqwen` startet, playing from a file |
| **M1** | **Lokale Wiedergabe**: sounddevice-Ausgang, Queue/Playlists/History (SQLite), yt-dlp-Suche + Download mit Cache | Play/Pause/Skip vom Terminal/Test-Client, Musik aus dem Mac-Lautsprecher |
| **M2** | **Jellyfin**: Suche/Durchsuchen/Playlists/Stream, Play-Counts, Resolver-Reihenfolge Jellyfin→yt-dlp | „Spiele Album X“ funktioniert gegen das echte Jellyfin |
| **M3** | **KI**: llm-Profile, Moderation-Texte, TTS-Ansagen, Chat-Eingabe + Tool-Calling („Frag DjQwen“), Autoplay-Vorschläge | DjQwen moderiert mit eigener Stimme und gehorcht natürlicher Sprache |
| **M4** | **App**: Tauri-Rumpf, Tray-Menü, Fenster mit Dashboard, Einstellungen (Jellyfin/LLM/Cache/Fades), Autostart, .dmg-Bau | Doppelklick auf DjQwen.app – kein Terminal mehr nötig |
| **M5** *(optional)* | Bär-Visual im Fenster, „Hochladen nach Jellyfin“-Aktion, Sleep-Blocker-Feinschliff, Icon/Branding „DjQwen“ | Politur |

## Technik-Entscheidungen (Vorschlag, bitte gegenlesen)

1. **Python-Core bleibt** (nicht neu in Rust/Swift geschrieben): Player/ytdl/store sind bereits getestet, PyAV+yt-dlp+Piper sind Python-dominiert. Nur die Hülle wird nativ.
2. **Kein Matrix/WebRTC mehr** – alle Call-Abhängigkeiten fliegen raus. (Optional später: ein „Berichte was ich spiele“-Matrix-Status, 20 Zeilen.)
3. **Menüleiste + Fenster via Tauri 2** mit WebView auf das bestehende Dashboard (statt Dashboard komplett nativ nachzubauen). Rust ist dabei „unsichtbar“ – der Alltagscode bleibt Python + HTML/JS.
4. **Cache, nicht Flüchtig**: Anders als das Vorbild speichert DjQwen downloaded Songs dauerhaft (begrenzt, aufräumbar) – gewünscht war ja gerade der „YouTube-Downloader für Songs, die Jellyfin nicht hat“.
5. **LLM nur OpenAI-kompatibel**: Profile `[{name, base_url, model, key}]`; „meine AIs“ sind damit beliebig viele (lokal hinter Ollama/LM-Studio mit OpenAI-Kompatibilität oder Cloud).

## Risiken / offene Punkte

- **YouTube-Blocking** auf der heimischen IP (der übliche 403/Zufalls-Spaghetticode):Gegenmaßnahmen aus dem Vorbild vorhanden (player-client-Wahl, Cookies); im Zweifel Cookies aus dem Mac-Browser.
- **Jellyfin-Transcoding**: spielt nur sauber, wenn der Mac das Format nativ kann oder Jellyfin transkodiert → Einstellung „Bevorzuge mp3/aac-Direct“ im Client.
- **PyAV/FFmpeg für die .app paketieren** (M4): machbar (PyInstaller bundled FFmpeg), einfachster Test-Pfad in M1 ist aber eh `pip install av`.
- **Piper auf Apple Silicon**: funktioniert (die `tts`-Einrichtung auf diesem Mac beweist es); für die App muss die Voice-Datei + Binary mit in den Bundle.
- **Lizenz/Quellherkunft**: musikbotmatrix-Code ist vom selben Autor (Lndr2501) – vor Übernahme kurz Lizenz-Status klären (Repo enthält keine LICENSE-Datei).
- **Noch offen:** Name des Kitsch-Features „Bär“ behalten oder neuer DjQwen-Avatar? Und: soll die App auch einen kleinen **Loudness-/ ReplayGain**-Ausgleich haben (wie Apple Music Sound Check), damit Jellyfin- und YouTube-Titel sich gleich laut anfühlen? (Empfehlung: ja, später in M3.)
