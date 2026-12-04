"""Offline-Ersatz fuer yt-dlp im CI-E2E (liegt per PYTHONPATH vor dem echten Paket).

Nutzt denselben Fake wie die API-/Integrationstests (``djqwen.api.testing.FakeYoutubeDL``):
Suche liefert feste Treffer, ein Download schreibt einen kurzen Sinuston als WAV. Kein Netz.
"""

from . import utils  # noqa: F401  (Kern greift auf yt_dlp.utils.DownloadError zu)
from djqwen.api.testing import FakeYoutubeDL as YoutubeDL  # noqa: F401
