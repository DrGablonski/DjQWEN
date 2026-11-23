# DjQwen

KI-DJ als Mac-App: Musik aus Jellyfin, fehlende Titel per yt-dlp in einen Dauer-Cache,
LLM-Moderation (OpenAI-kompatibel) mit Piper-Stimme, Steuerung über Menüleiste + Fenster.

Wiedergabe-, Misch- und Download-Bausteine stammen aus
[MusikBotMatrix](https://github.com/Lndr2501/musikbotmatrix) von Lndr2501
(Matrix-/Call-Layer entfernt, Datei-Cache statt Flüchtig-Downloads, lokaler
Audio-Ausgang statt WebRTC).

Plan: [PLAN.md](PLAN.md)

```bash
uv venv --python 3.12 && uv pip install -e ".[dev]"
.venv/bin/djqwen --diag
```
