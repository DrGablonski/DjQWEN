"""Schluessel aus Texten entfernen, bevor sie Logs, Ereignisse oder Clients erreichen.

Fehlermeldungen von PyAV/aiohttp enthalten gern die volle URL; Jellyfin-/API-Schluessel
(``ApiKey=…``, ``api_key=…``, ``token=…``) und Auth-Koepfe (``X-Emby-Token: …``,
``Token="…"``) werden zu ``***``.
"""

from __future__ import annotations

import logging
import re

_PATTERNS: tuple[tuple[re.Pattern[str], str], ...] = (
    (re.compile(r"(?i)\b((?:api_?key|access_?token|token)=)[^&\s'\"]+"), r"\1***"),
    (re.compile(r"(?i)\b(x-(?:emby|mediabrowser)-token:\s*)[^\s'\"\r\n]+"), r"\1***"),
    (re.compile(r'(?i)\b(token=")[^"]*(")'), r"\1***\2"),
    (re.compile(r"(?i)\b(authorization:\s*bearer\s+)[^\s'\"]+"), r"\1***"),
)


def redact(text: object) -> str:
    """``text`` als String mit geschwaerzten Schluesseln."""
    s = text if isinstance(text, str) else str(text)
    for rx, repl in _PATTERNS:
        s = rx.sub(repl, s)
    return s


class RedactingFormatter(logging.Formatter):
    """Logging-Formatter, der die fertige Zeile (inkl. Traceback) schwaerzt."""

    def format(self, record: logging.LogRecord) -> str:
        return redact(super().format(record))


__all__ = ["redact", "RedactingFormatter"]
