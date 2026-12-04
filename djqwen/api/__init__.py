"""HTTP/WS-API v1 (Routentabelle: tests/test_contracts.py; Client: macapp APIClient.swift).

``create_app(core, token=..., insecure=...)`` baut die aiohttp-Anwendung:

- Bearer-Token (``Authorization: Bearer …``; WebSocket auch ``?token=``), ``/healthz`` ohne Auth.
- Keine CORS-Header; Anfragen mit Browser-``Origin`` werden abgelehnt (ausser
  ``config.allowed_origins``), auf Loopback-Bindung zusaetzlich nur Loopback-``Host``
  (DNS-Rebinding).
- Fehler immer als ``{"error": "...", "code": "..."}``.
"""

from __future__ import annotations

from .server import create_app, run_server

__all__ = ["create_app", "run_server"]
