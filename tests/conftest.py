"""Gemeinsame Fixtures. Erzwingt: Tests laufen offline (nur Loopback-Verbindungen)."""

from __future__ import annotations

import ipaddress
import socket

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


_real_connect = socket.socket.connect
_real_connect_ex = socket.socket.connect_ex


def _offline_only(sock: socket.socket, address) -> None:
    if sock.family in (socket.AF_INET, socket.AF_INET6):
        host = address[0]
        try:
            ok = host == "localhost" or ipaddress.ip_address(host).is_loopback
        except ValueError:
            ok = False
        if not ok:
            raise RuntimeError(f"Tests muessen offline laufen – Verbindung zu {address!r} "
                               "(Fake-Dienste: djqwen.api.testing, yt-dlp mocken)")


@pytest.fixture(autouse=True)
def _kein_netz(monkeypatch):
    def connect(self, address):
        _offline_only(self, address)
        return _real_connect(self, address)

    def connect_ex(self, address):
        _offline_only(self, address)
        return _real_connect_ex(self, address)

    monkeypatch.setattr(socket.socket, "connect", connect)
    monkeypatch.setattr(socket.socket, "connect_ex", connect_ex)
