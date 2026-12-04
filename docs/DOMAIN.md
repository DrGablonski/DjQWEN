# DjQwen – Produktentscheidungen

Was der Code nicht von selbst sagt: Absichten, getroffene Entscheidungen, offene Wünsche.
Wie etwas gebaut ist, steht im Code und in den Tests.

## Prinzipien

1. **Jellyfin zuerst, YouTube füllt Lücken.** Resolver: Jellyfin → Cache → YouTube. Downloads
   bleiben dauerhaft im Cache (anders als das Vorbild), mit LRU-Limit und Pin.
2. **Ohne Netz trotzdem DJ.** LLM weg → Template-Ansagen und Badge „DJ offline“; Jellyfin weg →
   Cache spielt weiter. Nie Absturz, nie plötzliche Stille.
3. **Ein Nutzer, lokal, privat.** Kein Konto, keine Cloud-Pflicht; Keys im Schlüsselbund (die App
   reicht sie als Env an den Kern); das LLM sieht nur Metadaten, nie Audio.
4. **Nativ wie eine Mac-App.** Media-Tasten, Now Playing, Menüleiste, Hotkeys.

## Entschieden

- Quellenangabe MusikBotMatrix/Lndr2501 bleibt in der README.
- Weck-Radio nur mit Musik, keine Morgen-Ansage.
- Bär-DJ ist Standard-Visual (nativ, getaktet durch `beat`-Events); abwählbar auf Cover/Spektrum.
- Songlängen-Limit: 600 s nur für YouTube, für Jellyfin keins.
- Lokale Dateien nur unter freigegebenen Wurzeln (`file_roots`) oder dem Cache. Künftiges
  Drag&Drop gibt zuerst den Ordner als Wurzel frei, statt beliebige Pfade zu schicken.
- Jellyfin-Schlüssel verlässt den Kern nie: Cover laufen über `/api/v1/artwork/…` (relative
  `artwork_url`, gegen die API-Basis auflösen), Streams mit Auth-Köpfen statt URL-Parameter.
- Neustart = pausiert mit gefüllter Queue; die Position im Titel wird nicht wiederhergestellt.
- Bewusst nicht in v1: Matrix/WebRTC, mehrere Jellyfin-Server oder Nutzer, Geräte-Sync,
  Video/Chromecast, Spotify-Import.

## Offen (Wunschliste, Priorität S = soll, C = kann)

- S: ReplayGain-Glättung über Quellen; Sleep-Timer (auch per „Frag DjQwen“); Mitteilungen bei
  neuem Titel (ohne Autoplay-Spam); Weck-Radio; ID3-Tags + Cover beim Download;
  `djqwen://`-Links und Drag&Drop von YouTube-URLs; Spiegeln von Verlauf/Favoriten nach Jellyfin;
  Zurufe mitten im Song (LLM-Text an Drop-Erkennung); Persona-Editor; globaler Hotkey,
  Kurzbefehle/Siri; Updates/`.dmg`.
- C: 5-Band-EQ; Mini-Schwebefenster; Lyrics aus Jellyfin; Upload nach Jellyfin; M3U/CSV-Import;
  Sprachaufnahme (whisper.cpp); ListenBrainz-Scrobbling; Stimmungs-Tags/Smart-Playlists; Backups.
