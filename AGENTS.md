# DjQwen – Hinweise für Agenten

Python-Kern `djqwen/` (aiohttp-API auf 127.0.0.1) und SwiftUI-App `macapp/`, die den Kern als
Sidecar startet. `crates/` ist die eigenständige Rust-App (siehe README, `ci/run.sh rust-lint rust-test`). `legacy/` ist der alte Code: Referenz zum Nachschlagen, nie ändern.

Prüfen: `ci/run.sh py-lint py-unit py-e2e`; zusätzlich `ci/run.sh mac-build swift-e2e`, wenn
`macapp/` oder die HTTP-API berührt ist. Paketgrenzen, Umgebung nur in `config.py`, Offline-Tests,
Routentabelle und `model.py` (nur erweitern) prüfen `pyproject.toml` und `tests/test_contracts.py`.

Was kein Check abdeckt:
- Nichts darf zu Absturz oder Stille führen: fehlt Jellyfin, LLM, Piper oder Audio, läuft der Rest
  weiter und das Fehlende steht im Health-Status (LLM aus → Template-Ansagen).
- Der Kern ist streng (ungültige Eingaben → 4xx mit `{"error","code"}`), die App tolerant.
  API-Änderungen ziehen `macapp/Sources/DjQwen/Core/{APIClient,Models}.swift` und `ci/e2e` mit.
- Secrets (Token, API-Keys) nie in Logs, Events, `/settings` oder `diag`.
- Kommentare, Docstrings und Commit-Nachrichten deutsch wie im Bestand; Bezeichner ASCII.
- Die Mac-App lässt sich hier nur kompilieren, nicht ausführen: Verhalten am Mac nie als geprüft melden.
