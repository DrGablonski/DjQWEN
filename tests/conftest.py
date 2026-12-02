"""Gemeinsame Helfer für die WP2-Tests (Quellen + Bibliothek)."""

from __future__ import annotations

import pytest

from djqwen.model import Track, TrackRef


@pytest.fixture
def db(tmp_path):
    """Frische Bibliotheks-DB pro Test (wandert mit tmp_path mit)."""
    from djqwen.library.db import Database
    database = Database(str(tmp_path / "library.db"))
    yield database
    database.close()


@pytest.fixture
def make_track():
    def _make(ref: str = "youtube:dQw4w9WgXcQ", title: str = "Nightcall",
              artist: str = "Kavinsky", **kw) -> Track:
        return Track(ref=TrackRef.parse(ref), title=title, artist=artist, **kw)
    return _make
