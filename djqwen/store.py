"""SQLite-Speicher für Titel-Metadaten und Warteschlange.

Neu seit dem Mac-Port (C2/C3): Dateien werden NICHT mehr nach jeder Wiedergabe
gelöscht. Fertige Downloads liegen dauerhaft im Musik-Cache (siehe ``cache.py``)
und werden daraus wieder abgespielt. Diese Klasse führt nur noch die Metadaten
(Titel, URL, Länge), die Warteschlange, Playlists, Favoriten und Statistiken.

``set_file`` / ``release_file`` melden lediglich, ob (und wo) gerade eine
abspielbare Datei zum Titel bekannt ist – gelöscht wird hier nichts. Der
flüchtige Arbeitsordner ``tmp_dir`` wird beim Start geleert (Reste eines
Absturzes); der Cache-Ordner selbst bleibt immer bestehen.
"""

from __future__ import annotations

import logging
import os
import shutil
import sqlite3
import threading
from dataclasses import dataclass
from typing import Iterable

from .util import now_int

log = logging.getLogger(__name__)

SCHEMA = """
CREATE TABLE IF NOT EXISTS tracks (
    key         TEXT PRIMARY KEY,
    title       TEXT NOT NULL DEFAULT '',
    url         TEXT NOT NULL DEFAULT '',
    duration    REAL NOT NULL DEFAULT 0,
    uploader    TEXT NOT NULL DEFAULT '',
    added_at    INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS queue (
    pos        INTEGER PRIMARY KEY AUTOINCREMENT,
    track_key  TEXT NOT NULL,
    requester  TEXT NOT NULL DEFAULT '',
    added_at   INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS playlists (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    owner      TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS playlist_items (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    playlist_id INTEGER NOT NULL,
    track_key   TEXT NOT NULL,
    added_at    INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS favorites (
    user      TEXT NOT NULL,
    track_key TEXT NOT NULL,
    added_at  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user, track_key)
);
CREATE TABLE IF NOT EXISTS settings (
    name  TEXT PRIMARY KEY,
    value TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS plays (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    track_key TEXT NOT NULL,
    requester TEXT NOT NULL DEFAULT '',
    seconds   REAL NOT NULL DEFAULT 0,
    played_at INTEGER NOT NULL DEFAULT 0
);
"""
# Die frühere `hot`-Tabelle (hot_dir/hot_after) gibt es nicht mehr: das
# Übernehmen in eine Alt-DB gestört hat und dort nichts mehr gelöscht wird,
# wird sie bei existierenden Datenbanken stillschweigend hingenommen.
LEGACY_DROP = ("DROP TABLE IF EXISTS hot",)


@dataclass
class Track:
    key: str
    title: str = ""
    url: str = ""
    duration: float = 0.0
    uploader: str = ""
    added_at: int = 0
    abs_path: str = ""  # nur gesetzt, solange eine Datei zum Abspielen bekannt ist

    @property
    def playable(self) -> bool:
        return bool(self.abs_path) and os.path.exists(self.abs_path)


class TrackStore:
    def __init__(self, db_path: str, tmp_dir: str = "") -> None:
        os.makedirs(os.path.dirname(db_path) or ".", exist_ok=True)
        self.tmp_dir = tmp_dir
        self._lock = threading.RLock()
        self.db = sqlite3.connect(db_path, check_same_thread=False)
        self.db.row_factory = sqlite3.Row
        self.db.executescript(SCHEMA)
        for stmt in LEGACY_DROP:
            self.db.execute(stmt)
        self.db.commit()
        self._tracks: dict[str, Track] = {}
        # Absturzreste im Arbeitsordner wegräumen – fertige Dateien liegen im
        # Cache (cache.py) und werden hier niemals angefasst.
        if self.tmp_dir:
            shutil.rmtree(self.tmp_dir, ignore_errors=True)
            os.makedirs(self.tmp_dir, exist_ok=True)
        self._load()

    def _load(self) -> None:
        with self._lock:
            self._tracks.clear()
            for row in self.db.execute("SELECT key,title,url,duration,uploader,added_at FROM tracks"):
                self._tracks[row["key"]] = Track(
                    key=row["key"], title=row["title"], url=row["url"],
                    duration=row["duration"], uploader=row["uploader"],
                    added_at=row["added_at"])

    # ------------------------------------------------------- Metadaten
    def note_request(self, key: str, *, title: str = "", url: str = "",
                     duration: float = 0.0, uploader: str = "") -> Track:
        with self._lock:
            track = self._tracks.get(key)
            if track is None:
                track = Track(key=key, added_at=now_int())
                self._tracks[key] = track
            if title:
                track.title = title
            if url:
                track.url = url
            if duration:
                track.duration = duration
            if uploader:
                track.uploader = uploader
            self.db.execute(
                """INSERT INTO tracks (key,title,url,duration,uploader,added_at)
                   VALUES (?,?,?,?,?,?)
                   ON CONFLICT(key) DO UPDATE SET title=excluded.title, url=excluded.url,
                       duration=excluded.duration, uploader=excluded.uploader""",
                (track.key, track.title, track.url, track.duration, track.uploader,
                 track.added_at))
            self.db.commit()
            return track

    # ------------------------------------------------------- Dateien
    def set_file(self, key: str, path: str) -> None:
        """Merkt die abspielbare Datei des Titels (meist sein Cache-Pfad)."""
        with self._lock:
            self._tracks[key].abs_path = path

    def release_file(self, key: str) -> None:
        """Wiedergabe beenden: Datei bleibt im Cache liegen, nur der Hinweis
        wird entfernt – ``playable`` wird dadurch False, die Datei nicht weg."""
        with self._lock:
            track = self._tracks.get(key)
            if track is not None:
                track.abs_path = ""

    def release_all(self) -> None:
        with self._lock:
            for track in self._tracks.values():
                track.abs_path = ""

    # ------------------------------------------------------------ Abfragen
    def get(self, key: str) -> Track | None:
        with self._lock:
            return self._tracks.get(key)

    # ---------------------------------------------------------- Warteschlange
    def queue_add(self, key: str, requester: str = "") -> None:
        with self._lock:
            self.db.execute(
                "INSERT INTO queue (track_key, requester, added_at) VALUES (?,?,?)",
                (key, requester, now_int()),
            )
            self.db.commit()

    def queue_all(self) -> list[tuple[str, str]]:
        with self._lock:
            rows = self.db.execute(
                "SELECT track_key, requester FROM queue ORDER BY pos ASC").fetchall()
            return [(r["track_key"], r["requester"]) for r in rows]

    def queue_pop(self) -> tuple[str, str] | None:
        with self._lock:
            row = self.db.execute("SELECT * FROM queue ORDER BY pos ASC LIMIT 1").fetchone()
            if row is None:
                return None
            self.db.execute("DELETE FROM queue WHERE pos = ?", (row["pos"],))
            self.db.commit()
            return row["track_key"], row["requester"]

    def queue_clear(self) -> int:
        with self._lock:
            rows = self.db.execute("SELECT COUNT(*) AS c FROM queue").fetchone()
            self.db.execute("DELETE FROM queue")
            self.db.commit()
            return int(rows["c"])

    def queue_prune(self, valid: Iterable[str]) -> None:
        valid = set(valid)
        with self._lock:
            self.db.execute("DELETE FROM queue")
            for key in valid:
                self.db.execute(
                    "INSERT INTO queue (track_key, added_at) VALUES (?,?)", (key, now_int()))
            self.db.commit()

    # ------------------------------------------------------------ Playlists
    # Eine Playlist ist nur eine geordnete Liste von Titel-Schluesseln; die
    # Metadaten (Titel, URL) stehen wie immer in ``tracks``.
    def _playlist_id(self, name: str) -> int | None:
        row = self.db.execute("SELECT id FROM playlists WHERE name = ?", (name,)).fetchone()
        return None if row is None else int(row["id"])

    def playlist_create(self, name: str, owner: str = "") -> bool:
        with self._lock:
            if self._playlist_id(name) is not None:
                return False
            self.db.execute("INSERT INTO playlists (name, owner, created_at) VALUES (?,?,?)",
                            (name, owner, now_int()))
            self.db.commit()
            return True

    def playlist_delete(self, name: str) -> bool:
        with self._lock:
            pid = self._playlist_id(name)
            if pid is None:
                return False
            self.db.execute("DELETE FROM playlist_items WHERE playlist_id = ?", (pid,))
            self.db.execute("DELETE FROM playlists WHERE id = ?", (pid,))
            self.db.commit()
            return True

    def playlist_list(self) -> list[tuple[str, int]]:
        """[(Name, Anzahl Titel)] alphabetisch."""
        with self._lock:
            rows = self.db.execute(
                """SELECT p.name AS name, COUNT(i.id) AS n FROM playlists p
                   LEFT JOIN playlist_items i ON i.playlist_id = p.id
                   GROUP BY p.id ORDER BY p.name COLLATE NOCASE""").fetchall()
            return [(r["name"], int(r["n"])) for r in rows]

    def playlist_keys(self, name: str) -> list[str] | None:
        """Titel-Schluessel in Reihenfolge; None = Playlist gibt es nicht."""
        with self._lock:
            pid = self._playlist_id(name)
            if pid is None:
                return None
            rows = self.db.execute(
                "SELECT track_key FROM playlist_items WHERE playlist_id = ? ORDER BY id ASC",
                (pid,)).fetchall()
            return [r["track_key"] for r in rows]

    def playlist_add(self, name: str, key: str) -> bool:
        with self._lock:
            pid = self._playlist_id(name)
            if pid is None:
                return False
            self.db.execute(
                "INSERT INTO playlist_items (playlist_id, track_key, added_at) VALUES (?,?,?)",
                (pid, key, now_int()))
            self.db.commit()
            return True

    def playlist_remove(self, name: str, index: int) -> str | None:
        """Entfernt den index-ten Titel (1-basiert); gibt dessen Schluessel zurueck."""
        with self._lock:
            pid = self._playlist_id(name)
            if pid is None or index < 1:
                return None
            row = self.db.execute(
                "SELECT id, track_key FROM playlist_items WHERE playlist_id = ? "
                "ORDER BY id ASC LIMIT 1 OFFSET ?", (pid, index - 1)).fetchone()
            if row is None:
                return None
            self.db.execute("DELETE FROM playlist_items WHERE id = ?", (row["id"],))
            self.db.commit()
            return row["track_key"]

    # ------------------------------------------------------------ Favoriten
    # Pro Nutzer (Matrix-ID, klein geschrieben) eine Liste von Titel-Schluesseln.
    def fav_add(self, user: str, key: str) -> bool:
        """False, wenn der Titel schon in den Favoriten ist."""
        with self._lock:
            cur = self.db.execute(
                "INSERT OR IGNORE INTO favorites (user, track_key, added_at) VALUES (?,?,?)",
                (user.lower(), key, now_int()))
            self.db.commit()
            return cur.rowcount > 0

    def fav_keys(self, user: str) -> list[str]:
        with self._lock:
            rows = self.db.execute(
                "SELECT track_key FROM favorites WHERE user = ? ORDER BY added_at ASC, rowid ASC",
                (user.lower(),)).fetchall()
            return [r["track_key"] for r in rows]

    def fav_remove(self, user: str, index: int) -> str | None:
        """Entfernt den index-ten Favoriten (1-basiert); gibt dessen Schluessel zurueck."""
        keys = self.fav_keys(user)
        if index < 1 or index > len(keys):
            return None
        with self._lock:
            self.db.execute("DELETE FROM favorites WHERE user = ? AND track_key = ?",
                            (user.lower(), keys[index - 1]))
            self.db.commit()
        return keys[index - 1]

    # ------------------------------------------------------------ Statistik
    def play_log(self, key: str, requester: str, seconds: float = 0.0) -> None:
        with self._lock:
            self.db.execute(
                "INSERT INTO plays (track_key, requester, seconds, played_at) VALUES (?,?,?,?)",
                (key, requester.lower(), float(seconds or 0), now_int()))
            self.db.commit()

    def top_tracks(self, limit: int = 10, since: int = 0) -> list[tuple[str, int]]:
        """[(Titel-Schluessel, Anzahl Wiedergaben)], haeufigste zuerst."""
        with self._lock:
            rows = self.db.execute(
                """SELECT track_key, COUNT(*) AS n FROM plays WHERE played_at >= ?
                   GROUP BY track_key ORDER BY n DESC, MAX(id) DESC LIMIT ?""",
                (since, limit)).fetchall()
            return [(r["track_key"], int(r["n"])) for r in rows]

    def top_listeners(self, limit: int = 10, since: int = 0) -> list[tuple[str, int, float]]:
        """[(Nutzer, Anzahl Titel, Sekunden)], meiste Musik zuerst."""
        with self._lock:
            rows = self.db.execute(
                """SELECT requester, COUNT(*) AS n, SUM(seconds) AS s FROM plays
                   WHERE played_at >= ? GROUP BY requester ORDER BY s DESC, n DESC LIMIT ?""",
                (since, limit)).fetchall()
            return [(r["requester"], int(r["n"]), float(r["s"] or 0)) for r in rows]

    # ------------------------------------------------------------ Einstellungen
    def setting(self, name: str, default: str = "") -> str:
        with self._lock:
            row = self.db.execute("SELECT value FROM settings WHERE name = ?", (name,)).fetchone()
        return row[0] if row else default

    def set_setting(self, name: str, value: str) -> None:
        with self._lock:
            self.db.execute("INSERT INTO settings (name, value) VALUES (?,?) "
                            "ON CONFLICT(name) DO UPDATE SET value = excluded.value", (name, value))
            self.db.commit()

    # ------------------------------------------------------------ pro Nutzer (Dashboard)
    def playlists_full(self) -> list[dict]:
        """Alle Playlists mit Besitzer und Anzahl Titel."""
        with self._lock:
            rows = self.db.execute(
                """SELECT p.name AS name, p.owner AS owner, COUNT(i.id) AS n FROM playlists p
                   LEFT JOIN playlist_items i ON i.playlist_id = p.id
                   GROUP BY p.id ORDER BY p.name COLLATE NOCASE""").fetchall()
        return [{"name": r["name"], "owner": r["owner"], "count": int(r["n"])} for r in rows]

    def playlist_owner(self, name: str) -> str | None:
        with self._lock:
            row = self.db.execute("SELECT owner FROM playlists WHERE name = ?", (name,)).fetchone()
        return None if row is None else row["owner"]

    def top_of(self, user: str, limit: int = 10) -> list[tuple[str, int]]:
        with self._lock:
            rows = self.db.execute(
                """SELECT track_key, COUNT(*) AS n FROM plays WHERE lower(requester) = ?
                   GROUP BY track_key ORDER BY n DESC, MAX(id) DESC LIMIT ?""",
                (user.lower(), limit)).fetchall()
        return [(r["track_key"], int(r["n"])) for r in rows]

    def recent_of(self, user: str, limit: int = 10) -> list[str]:
        with self._lock:
            rows = self.db.execute(
                """SELECT track_key FROM plays WHERE lower(requester) = ?
                   GROUP BY track_key ORDER BY MAX(id) DESC LIMIT ?""",
                (user.lower(), limit)).fetchall()
        return [r["track_key"] for r in rows]

    def totals_of(self, user: str) -> dict:
        with self._lock:
            row = self.db.execute(
                "SELECT COUNT(*) AS n, COALESCE(SUM(seconds), 0) AS s FROM plays WHERE lower(requester) = ?",
                (user.lower(),)).fetchone()
        return {"plays": int(row["n"]), "seconds": float(row["s"])}

    def close(self) -> None:
        with self._lock:
            self.db.close()
