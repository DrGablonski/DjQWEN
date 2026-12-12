"""Einstiegspunkt fuer den gebuendelten Python-Kern (``djqwen-core``).

PyInstaller baut dieses Skript zu ``macapp/build/core/djqwen-core/djqwen-core``
(eigener Ordner-Build, siehe djqwen-core.spec + build-core.sh). Die App startet den
Binär direkt mit ``serve --port <p>`` – ohne Python-Installation und ohne Repo.
"""

from djqwen.__main__ import main

if __name__ == "__main__":
    raise SystemExit(main())