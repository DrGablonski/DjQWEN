# DjQwen

KI-DJ als Mac-App: Musik aus Jellyfin, fehlende Titel per yt-dlp in einen Dauer-Cache,
LLM-Moderation (OpenAI-kompatibel) mit Piper-Stimme, Steuerung über eine native SwiftUI-App.

Wiedergabe-, Misch- und Download-Bausteine stammen ursprünglich aus
[MusikBotMatrix](https://github.com/Lndr2501/musikbotmatrix) von Lndr2501.

```bash
uv venv --python 3.12 && uv pip install -e ".[dev]"
.venv/bin/djqwen --help          # serve, play, diag
ci/run.sh --help                 # Lint, Tests, E2E, Mac-Compile-Check
```

Konfiguration (TOML, Umgebung, Rangfolge, Pfade): Kopf von `djqwen/config.py`.
