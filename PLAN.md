# DjQwen – Feature- & Architektur-Dokument (Plan v2)

**Stand:** 23.11.2026 · **Vorlage:** [MusikBotMatrix](https://github.com/Lndr2501/musikbotmatrix) (Bär-DJ, „DJ Quenn“ → „DJ Kwen“) · **Status:** Feature-Abstimmung vor Code-Start

> **Kurzfassung der Vision:** Der DJ aus dem Matrix-Bot zieht vom Homelab-Container auf den Mac um. Keine Matrix, kein Call, kein Stream – DjQwen spielt lokal über die Mac-Lautsprecher (oder AirPlay), zieht Musik aus dem **Jellyfin**, lädt fehlende Songs per **yt-dlp in einen Dauer-Cache**, und ein **LLM (OpenAI-kompatibel)** ist das Gehirn des DJs: Moderation mit echter Stimme (Piper), Steuerbarkeit in natürlicher Sprache, Autoplay als „24/7-Radiosender“ mit Ansagen.

## 1. Design-Prinzipien

1. **Kern wiederverwenden, nicht neu erfinden.** Player-Mix-Loop, yt-dlp, SQLite-Store und Dashboard kommen aus dem getesteten Vorbild; nur Matrix/WebRTC-Layer werden entfernt.
2. **Erst Jellyfin, dann YouTube.** Die eigene Bibliothek ist erste Wahl; YouTube ist die Lücke, die Jellyfin nicht füllt – und wird deshalb sauber gecacht und getaggt.
3. **Ohne Internet trotzdem DJ.** Fällt die LLM-API aus, moderiert DjQwen mit den alten Template-Texten weiter; fällt Jellyfin aus, spielt der Cache weiter. Nichts darf zu Absturz oder Stille führen.
4. **Nativ wie eine Mac-App.** Media-Tasten, Now Playing (Kontrollzentrum/Sperrbildschirm), Menüleiste, Hotkeys, Mitteiligungen – DjQwen benimmt sich wie Spotify am Mac, nicht wie ein Web-Tab.
5. **Ein Nutzer, lokal, privat.** Kein Konto, kein Cloud-Zwang; API-Keys liegen im macOS-Schlüsselbund; die LLM sieht nur Song-Metadaten, nie gehörte Inhalte.

## 2. Feature-Katalog

Prioritäten: **M** = muss in v1 (Minimum Complete Product) · **S** = soll, kommt in v1 wenn machbar · **C** = kann, nach v1 möglich.

### A · Wiedergabe & macOS-Integration

| ID | Priorität | Feature | Beschreibung |
|----|---|---------|--------------|
| A1 | M | Lokaler Audio-Ausgang | 48-kHz-Stereo-Mix-Loop aus dem Vorbild (PyAV-Decodierung, numpy), Ausgabe über `sounddevice`/PortAudio direkt an die Mac-Audioausgabe. |
| A2 | M | Crossfade & Fades | Weiche Titelübergänge (Default 6 s), Fade-In, „sanft stoppen“, kurzes Ausblenden bei Skip – alle Regler aus dem Dashboard des Vorbilds. |
| A3 | M | Lautstärke 0–300 % | Globaler Gain + pro Titel; Ducking für Ansagen (Musik leiser während TTS). |
| A4 | M | Media-Tasten & Now Playing | `MPRemoteCommandCenter`/`MPNowPlayingInfoCenter` (PyObjC): Play/Pause/NEXT/PREV über Tastatur, Touch-Bar, Kontrollzentrum, Sperrbildschirm; Titel+Cover sichtbar, „playbackState“ korrekt. |
| A5 | M | Ausgabegerät-Wahl | Dropdown (System, Kopfhörer …); AirPlay-Geräte funktionieren automatisch, weil es CoreAudio-Geräte sind. |
| A6 | M | Sleep-Blocker | Mac schläft nicht während Wiedergabe (Power-Assertion), fällt zurück, wenn pausiert. |
| A7 | S | ReplayGain / Sound Check | Titel aus Jellyfin und YouTube-Downloads fühlen sich gleich laut an (Lautheitsmessung beim Import in den Cache-Index, Glättung im Mix-Loop). |
| A8 | S | Sleep-Timer | „Stop in 30 min“ – auch per Spracheingabe („DjQwen, schluss in einer halben Stunde“). |
| A9 | S | Mitteiligungen | macOS-Notification bei neuem Titel (abschaltbar), mit Cover; nie bei jedem Autoplay-Song spammen (Threshold). |
| A10 | S | Weck-Radio | DjQwen startet Musik um Weckzeit (Radio aus Playlist/Queue, sanft hochfahrend). Bewusst **ohne** Morgen-Ansage (entschieden) – DjQwen weckt nur mit Musik. |
| A11 | C | Equalizer | Einfacher 5-Band-EQ (Biquads im Mix-Loop), Presets; erst wenn A7 nicht reicht. |
| A12 | C | Mini-Schwebefenster | Abnehmbares Now-Playing-Kärtchen (Cover animiert zum Beat) – nutzt die Audioanalyse aus dem Player. |

### B · Jellyfin-Integration (Hauptquelle)

| ID | Priorität | Feature | Beschreibung |
|----|---|---------|--------------|
| B1 | M | Verbindung & Bibliotheken | Server-URL + API-Key (Schlüsselbund); Musikbibliotheken/Ordner auswählbar; Verbindungstest im Einstellungsassistenten; Multi-Server später denkbar, v1: einer. |
| B2 | M | Durchsuchen & Suchen | Künstler / Alben / Titel / Jellyfin-Playlists / „Zuletzt hinzugefügt“ / „Zufällig“ / „Häufig gespielt“; Volltextsuche mit sofortigen Treffern. |
| B3 | M | Streamen | Direct-Stream via `api_key`-URL; Codec-Check: kann der Mac das nicht, Jellyfin transkodieren lassen (Einstellung „Bevorzuge Direct Play“). |
| B4 | M | Play-Counts zurückschreiben | `/Sessions/Playing` melden, damit „Zuletzt gespielt“/Statistik im Jellyfin stimmt – und der DJ weiß, was schon lief. |
| B5 | M | Jellyfin-Playlists nutzen | Bestehende Playlists sehen, abspielen, anhängen; eigene DjQwen-Playlists bleiben lokal (Konflikt vermeiden). |
| B6 | S | „Radio wie dieser Titel“ | Autoplay aus Jellyfin-Suche: gleicher Interpret / ähnliche Alben / „For You“ als Saat für den DJ-Modus. |
| B7 | S | Play-History synchron | Was DjQwen spielt (auch YouTube-Cache) optional in eine „DjQwen“-Playlist/Jellyfin-Ordner als Verlauf spiegeln. |
| B8 | C | Texte/Lyrics | Falls Jellyfin-Lyrics-Plugin vorhanden: Untertitel im Player-Bereich. |

### C · Resolver, YouTube & Cache

| ID | Priorität | Feature | Beschreibung |
|----|---|---------|--------------|
| C1 | M | Resolver-Reihenfolge | Suchanfrage/Link → erst Jellyfin, dann YouTube (yt-dlp). Treffer zeigt klar die Quelle (Icon Jellyfin/YouTube) in UI und Queue. |
| C2 | M | Dauer-Cache | `~/Library/Caches/DjQwen/` – Songs bleiben (bewusst **anders** als das Vorbild, das alles löscht). SQLite-Index: Titel, Interpret, Quelle, Datum, Größe, Pfad, Lautheit, Cover. |
| C3 | M | Cache-Verwaltung | Größenlimit (Default 20 GB), LRU-Aufräumung, „Behalten“-Pin pro Song, Liste aller Downloads mit Löschen-Aktion im Fenster. |
| C4 | M | yt-dlp-Robustheit | Einstellungen aus dem Vorbild: Player-Client-Wahl (`tv`/`android`/…), Cookie-Datei gegen Bot-Walls, `MAX_SONG_SECONDS`. Download mit Fortschritt in der UI. |
| C5 | S | ID3-Tags beim Download | Interpret, Album, Titel, Jahr, Cover eingebettet – damit Spotlight/Finder und andere Mac-Apps die Dateien verstehen und DjQwen-Suche auch über den Finder läuft. |
| C6 | S | YouTube-Links überall | URL-Schema `djqwen://` + Drag&Drop ins Fenster: `youtube.com/watch?v=…`-Link irgendwo her → Vorschau (Titel/Cover/Dauer) → „Jetzt / Als Nächstes / Hinten an / In Queue mit Playlist“. |
| C7 | S | Qualität wählbar | „Nur Audio (bestes, m4a/opus)“ Default; optional beste Quelle. Keine 4K-Videos für Musik. |
| C8 | C | Hochladen nach Jellyfin | „Diesen Song in die Bibliothek“: Upload in konfigurierbaren Jellyfin-Musikordner + Bibliotheks-Scan anstoßen (bewusst nicht im Default – entschieden wurde Lokal-Cache). |
| C9 | C | M3U/CSV-Import | Playlists aus anderen Diensten importieren. |

### D · DjQwen-KI (OpenAI-kompatibel) & Stimme

| ID | Priorität | Feature | Beschreibung |
|----|---|---------|--------------|
| D1 | M | LLM-Profile | Liste `[{name, base_url, model, api_key(Schlüsselbund)}]`; umschaltbar als **DJ-Persona** (anderer Name/Charakter/Prompt). So lassen sich „mehrere AIs“ (Homelab-Qwen, Cloud) verbinden. |
| D2 | M | Moderation zwischen Titeln | Ersetzt die Zufalls-Template-Texte des Vorbilds: Der DJ sagt, was lief, wem der nächste gehört, was kommt – Kontext: Titel/Metadaten, Uhrzeit/Zeitzone, Playlist, Play-History, Stimmungs-Analyse (BPM/Lautheit aus dem Player). Fallback: Templates, wenn API down. |
| D3 | M | „Frag DjQwen“ | Chat-/Befehlsfeld (Fenster + Menüleiste): „spiel was Ruhiges“, „mehr 90er“, „den letzten nochmal“, „mehr Bass“, „Soul tonight“. Antwort per Tool-Call auf interne Befehle (`play`, `search`, `queue_add`, `volume`, `skip`, `playlist_*`, `mood_tags` …) + kurzer verbale Antwort. |
| D4 | M | Piper-TTS | Stimme wie im Vorbild: `de_DE-thorsten-medium`, `DJ_NAME=DjQwen`, `DJ_NAME_SPOKEN=DJ Kwen`. Voice-Datei mit in der App. Ansagen werden über den Mix-Loop gelegt (Ducking). |
| D5 | S | DJ-Modus (24/7-Radio) | Bei leerer Queue sucht der DJ selbst: Saat (Playlist, „Radio wie…“, Favoriten, Stimmung) → Jellyfin-Suche + History → Vorschlagsliste, die DJ-Logik (mit LLM) entscheidet und moderiert. Startbar per Button „Leg auf!“ oder Hotkey. |
| D6 | S | Zurufe mitten im Song | Wie im Vorbild (`ZURUF_ENABLED`), aber Texte vom LLM generiert und an Song-Events gekoppelt (Drop-Erkennung ist im Player schon drin). Abschalbar, Abstand konfigurierbar. |
| D7 | S | DJ-Gedächtnis | SQLite-Statistik (meistgehörte Interpreten, Abwesenheit „seit 3 Wochen nicht gehört“) als Kontext für Vorschläge und Moderation („Das ist lange her – was geht?“). |
| D8 | S | Persona-Editor | Einstellbares System-Prompt, Name, Sprachstil pro Profil; „sprich kurz/lang/deutsch/flapsig“. |
| D9 | C | Morgen-Ansage *(zurückgestellt)* | Wecken nur mit Musik (entschieden); falls später doch gewünscht: LLM-Briefing aus Zeit + optionalen Tools (Wetter/Kalender), standardmäßig aus. |
| D10 | C | Sprachaufnahme | Mikro-Knopf am „Frag DjQwen“-Feld, lokal transkribiert (z. B. whisper.cpp), damit der DJ auch gesprochen Befehle bekommt. |
| D11 | C | ListenBrainz/Scrobbling | Play-Verlauf an Selbstbau-Scrobbler (Maloja/ListenBrainz) melden – Homelab-Nice-to-have. |

### E · Bibliothek & Organisation (lokal)

| ID | Priorität | Feature | Beschreibung |
|----|---|---------|--------------|
| E1 | M | Queue | Jetzt/Nächstes/hinten, per Drag&Drop sortieren, aus allen Quellen mischbar; Zustand überlebt Neustart. |
| E2 | M | Playlists & Favoriten | Lokal (wie Vorbild): anlegen, bearbeiten, mischbar abspielen, „als Nächstes“. |
| E3 | M | Play-History | Was lief wann (Quelle dabei); Basis für DJ-Gedächtnis und „zuletzt gehört“-Verbot im Autoplay. |
| E4 | S | Favoriten-Sync Richtung Jellyfin | „Gefällt mir“ lokal; optional auf Jellyfin-Favoriten spiegeln. |
| E5 | S | Statistik | Top-Interpreten/Woche, Minuten gehört – wie der Statistik-Tab im Vorbild-Dashboard, mit DJ-Bezug („Dein meistes diese Woche: …“). |
| E6 | C | Stimmung-Tags | Auto-Tags aus Audioanalyse (ruhig/energisch/BPM) + LLM; Smart-Playlists danach („Nur Chilled ab 21 Uhr“). |

### F · Benutzeroberfläche

| ID | Priorität | Feature | Beschreibung |
|----|---|---------|--------------|
| F1 | M | Menüleiste-Icon | Immer da: Cover + mitlaufender Titel, Play/Pause/Skip/Prev, Lautstärke, „Frag DjQwen…“, DJ-Modus an/aus, Einstellungen, „DjQwen starten/beenden“. App-Fenster lässt sich ganz schließen – Steuerung bleibt über die Menüleiste möglich. |
| F2 | M | Hauptfenster – Now Playing | Großes Cover, Titel/Interpret/Album, Fortschrittsbalken (Seek), ±10 s, Loop/Shuffle, Lautstärke, Crossfade-Regler, Quellen-Badge; Visual nach Vorbild: Bär-DJ (G1, auf Cover/Spektrum abwählbar). |
| F3 | M | Hauptfenster – Queue & Suche | Tabs/Seiten: Queue (ziehen zum Sortieren), „Frag DjQwen“, Jellyfin-Browse (Künstler/Alben/Playlists), Suchfeld mit Treffern („Jetzt“, „Als Nächstes“, „Hinten an“), Cache-Verwaltung, Playlists/Favoriten, Verlauf/Statistik. |
| F4 | M | Einstellungen-Assistent | Erster Start: 3 Schritte (Jellyfin → LLM-Profil → Audioausgabe), dann frei unter „Einstellungen“: Server/Keys (Schlüsselbund), Quellen-Reihenfolge, Cache-Limit, Fades, TTS-Voice, Autostart, Hotkeys. |
| F5 | M | Design | Dunkles/macOS-Modus-followendes UI (Vorbild-Dashboard modernisiert), Cover-Farbverläufe, Tastatur: Leertaste Play/Pause in der App, ⌘-Hotkeys wie Spotify. |
| F6 | S | Fenster-Autostart & Autostart als App | Login-Item (Tauri-Autostart-Plugin); nach Start spielt DjQwen die letzte Queue fort (optional: „leise fortsetzen“). |
| F7 | S | Globaler Hotkey | Systemweit (z. B. ⌥Space): „Frag DjQwen“-Overlay; ⌥←/→ Skip. (Tauri global-shortcut-Plugin.) |
| F8 | S | Kurzbefehle/Siri | Tauri-App-Shortcuts: „spiel Playlist X“, „mehr Bass“ – damit Siri/Kurzbefehle-App DjQwen steuern kann. |
| F9 | C | Multi-Window | Eigenes Queue-Fenster oder Mini-Player auf zweitem Bildschirm. |

### G · Betrieb, Daten, Verlässlichkeit

| ID | Priorität | Feature | Beschreibung |
|----|---|---------|--------------|
| G1 | S | Bär-Visual | **Standard-Look wie im Original:** Der eingebaute Bär-DJ am Pult (Bär-Loops, LED-Wand, Equalizer aus dem laufenden Audio, `baer.py` + `baer_assets` aus dem Vorbild) läuft im App-Fenster statt eines Streams. Später optional: eigenes „baer-qwen“-3D-Paket via `tools/baer3d` (Blender). Abwählbar auf Cover/Spektrum; Wiedergabe funktioniert immer auch ganz ohne Visual. |
| G2 | M | Self-Test | „Diagnose“-Knopf (wie `--check` im Vorbild): Jellyfin erreichbar?, LLM antwortet?, Piper ok?, Audio-Gerät ok?, yt-dlp-Testdownload? – mit grünen/roten Punkten im Einstellungs-Tab. |
| G3 | M | Sidecar-Überwachung | Tauri startet/stoppt den Python-Core, startet ihn mit Backoff neu, UI zeigt Verbindungsstatus; Core schreibt Rotations-Logs nach `~/Library/Logs/DjQwen/`. |
| G4 | M | Sichere Ablage | API-Keys/Jellyfin-Token im macOS-Schlüsselbund (Tauri-Stronghold oder `security`-CLI), Einstellungen als JSON unter Application Support. |
| G5 | M | Nur-localhost-API | Kern-HTTP-Server lauscht auf `127.0.0.1`, Token aus Schlüsselbund; kein unbeaufsichtigter Netzzugriff. |
| G6 | S | Updates & Versionierung | `.dmg`-Bau + „Auf Updates prüfen“ (Gitea-Release oder Sparkle-artig); Version unten in Einstellungen. |
| G7 | C | Backups | SQLite + Einstellungen auf Wunsch in Homelab-Ordner sichern (Seafile). |

## 3. UI-Konzept (Klickbeschreibung)

**Menüleiste** (Icon + Mini-Zeile): `▶︎/⏸ · Titel – Interpret · ⏭ · Lautstärke · Frag DjQwen… · DJ-Modus ☀︎ · Einstellungen · Beenden`

**Hauptfenster** (Tab-Leiste wie Apple Music):
- **Hören** – Now Playing links (Cover, Controls, Fortschritt), rechts die laufende Queue (ziehen, „als Nächstes“).
- **Suchen** – ein Feld: liefert Jellyfin-Treffer **und** (wenn leer oder gewechselt) YouTube-Treffer; Buttons *Jetzt / Als Nächstes / Hinten an*.
- **Frag DjQwen** – Chat-Verlauf oben, darunter „Vorschläge“ (DJ-Modus-Auswahl, „Heute Abend“-Playlists aus dem LLM).
- **Bibliothek** – Jellyfin-Browse (Künstler/Alben/Playlists/Zuletzt gehört) + lokale Playlists/Favoriten + Cache-Downloads (mit Löschen/Pinnen).
- **Verlauf & Statistik** – Timeline, Top-Interpreten.
- **Einstellungen** – Profile (LLM), Jellyfin, Audio, Cache, DJ-Persona, Hotkeys, Diagnose (G2), „Über“.

## 4. Datenmodell (SQLite, `store.py` ausgebaut)

```
tracks(id, title, artist, album, duration, source, jf_id, url, path,
       loudness_lufs, bpm_hint, cover_path, cached_at, size, pinned)
queue(id, position, track_id, added_by, added_at)
playlists(id, name, created_at) / playlist_tracks(playlist_id, track_id, pos)
favorites(track_id, created_at)
history(id, track_id, started_at, ended_at, reason)        -- skip/finished/boot
settings(key, value)                                        -- Fades, Quellen-Reihenfolge, DJ-Modus …
llm_profiles(id, name, base_url, model, persona_prompt, enabled)
cache_stats(track_id, plays, last_played)                   -- für DJ-Gedächtnis (D7)
```

## 5. Kern-API (REST + WebSocket auf localhost)

- `GET /state` · `WS /events` – vollständiger Player-/Queue-/DJ-Status, Push bei jedem Wechsel (UI, Tray, Now-Playing synchron halten).
- `POST /play` `{query|url|track_id, mode: now|next|append}` · `POST /queue/…` · `POST /player/{pause|resume|skip|prev|seek|volume|loop|shuffle}`
- `POST /ask` `{text}` → LLM-Tool-Call-Ausführung; Antwort `{said, actions}` (D3).
- `GET /search?q=` (Jellyfin + YouTube parallel, Quellen-Markierung) · `GET /jellyfin/…` · `GET /cache/…`
- `POST /dj/toggle` (DJ-Modus) · `POST /settings/…` · `GET /diag` (G2)

## 6. LLM-Integration im Detail

- **Profile:** OpenAI-kompatibel (`/chat/completions`), `base_url` frei (Ollama/LM-Studio/Qwen-Proxy/Cloud); Key im Schlüsselbund. Timeout + Retries; Health in G2.
- **Tools** (funktioneller Call): `search(query, source)`, `play(tracks, mode)`, `queue_action`, `player_action`, `playlist_*`, `dj_mode(on/off)`, `sleep_timer(min)`, `now_playing()`, `history(limit)` – der Rest bleibt Sache des Kerns.
- **Kontext pro Moderation:** letzter Titel + Quelle, nächste Queue, Uhrzeit/Zeitzone, Play-Frequenzen aus D7, grobe Song-Stimmung (BPM/Lautheit/Drop aus dem Player), Persona-Prompt.
- **Zwei Modi:** `say(text)` für reine Moderation → Piper; `act(tool_calls)` für Befehle. Beides kann ein Call liefern.
- **Notpfad:** API down → Templates wie im Vorbild (moderation.py), UI-Status-Badge „DJ offline“.

## 7. Meilensteine mit Abnahmekriterien

| # | Meilenstein | Abnahmekriterium (Definition of Done) |
|---|-------------|----------------------------------------|
| **M0** | Grundgerüst | Repo läuft: `uv sync`, `djqwen --diag` zeigt alle Abhängigkeiten (PyAV, sounddevice, Piper, yt-dlp) grün; Vorbild-Code ohne Matrix/WebRTC/LiveKit/diddy importiert; Tests aus dem Vorbild für player/store/ytdl grün. |
| **M1** | Wiedergabe lokal (A1–A6) | Terminalbefehl `djqwen play "query"` spielt aus den Mac-Boxen; Media-Tasten und Now Playing funktionieren; Seek/Volume/Loop/Shuffle über die API; Mac wacht während Wiedergabe nicht auf. |
| **M2** | Jellyfin (B1–B5) | Gegen das echte Homelab-Jellyfin: Suche liefert Titel und spielt sie; Jellyfin zeigt „Zuletzt gespielt“ korrekt; Playlists abspielbar; Ausfallsicherheit getestet (Jellyfin aus → Cache läuft). |
| **M3** | Resolver+Cache (C1–C7) | Fehlender Titel lädt per yt-dlp, landet getaggt im Cache, zweites Abspielen ist sofort (kein Re-Download); Limit räumt LRU auf; Quellen-Badges sichtbar; `djqwen://`-Link aus dem Browser landet als Vorschau in der App. |
| **M4** | DJ-KI+Stimme (D1–D6) | Zwischen zwei Titeln kommt eine LLM-Moderation in Piper-Stimme (mit Ducking); „Frag DjQwen: spiel was Ruhiges“ legt passend aus Jellyfin los; API-Ausfall → Templates; DJ-Modus füllt eine leere Queue selbst und moderiert. |
| **M5** | App-Hülle (F1–F6, G2–G5) | `DjQwen.app` per Doppelklick: Tray mit Now Playing + Steuerung, Fenster mit allen Tabs, Autostart funzt, Keys im Schlüsselbund, Sidecar stirbt nicht (Kill-Test → Neustart), `.dmg` gebaut. |
| **M6** | Politur (A7–A10, D7–D8, E4–E5, F7–F8, G1) | ReplayGain-Gleichmäßigkeit hörbar bestätigt; Sleep-Timer/Weck-Radio getestet; globale Hotkeys + Kurzbefehle; Statistik-Tab; Bär-Visual optional an. |

**Reihenfolge-Begründung:** Erst muss *irgendwas* aus der Box klingen (M1), dann die Hauptquelle (M2), dann die Lücke schließen (M3), dann der DJ sprechen (M4), dann die App-Schale (M5) – die App kann früher als Test-UI schon das Dashboard nutzen, native Hülle am Ende, weil sie wenig am Kern ändert.

## 8. Bewusst raus (v1)

- Matrix/Element Call/WebRTC komplett (kein zweites Gerät, das DjQwen „anruft“).
- Multi-Server-Jellyfin, Multi-User, Synchronisation zwischen Geräten.
- Video-Ausgabe an externes Display / Chromecast / Voll-Bearbeitung.
- Spotify-Import/-Connect, DSP-Ketten, Cross-Device-AirPlay-Steuerung.

## 9. Risiken & entschiedene offene Punkte

| Punkt | Stand |
|---|---|
| Lizenz des Vorbilds | **Entschieden:** Code wird ohne Nachfrage übernommen (Repo privat/lokal); Quellenangabe musikbotmatrix + Autor bleibt der Fairness halber in der README. |
| YouTube-Blocking (403/Cookies) | Gegenmaßnahmen wie im Vorbild (Client-Wahl, Cookie-Datei). Test in M3 mit deiner Heim-IP. |
| Jellyfin-Formate | Direct Play nur bei Mac-tauglichen Codecs, sonst Jellyfin-Transcoding; Einstellung „Bevorzuge Direct Play“+Fallback-Regel. |
| PyAV/FFmpeg + Piper in .app | M5: PyInstaller/Nuitka-Bundle, Piper-Voice + ARM64-Binary rein; auf dem Mac schon vorhanden → gutes Testbett. |
| „DJ offline“- UX | **Entschieden:** Template-Texte wie im Vorbild ansagen, Badge „DJ offline“ in der App – nie plötzlich still. |
| DJ-Avatar | **Entschieden:** Look wie im Original – eingebauter Bär-DJ als Standard-Visual (G1); 3D-Paket „baer-qwen“ später optional. |
| Weck-Radio A10 | **Entschieden:** nur Musik, keine Morgen-Ansage (D9 zurückgestellt). |
| Song-Länge | Vorbild-Limit `MAX_SONG_SECONDS=600` – für ganze Alben/Long-Sets als Radio-Saat hochsetzen oder per Quelle getrennt? (kleine Stellschraube, Default: aus für Jellyfin, 600 s für YouTube) |
