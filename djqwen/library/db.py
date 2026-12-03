"""Die eine SQLite-Datenbank der Bibliothek (WP2, Plan C).

Eine Datei (Standardort setzt WP5, z. B. ``~/Library/Application Support/
DjQwen/library.db``), mehrere Tabellen: ``tracks`` (bekannte Titel, damit
Suchtreffer auch offline UI-Metadaten haben), ``cache_entries``, ``plays``,
``playlists``/``playlist_tracks``, ``settings`` und ``queue_state``. Kein
Multi-User-Schema – DjQwen ist eine persönliche Mac-App (REWRITE §1).

Wandern: ``MIGRATIONS`` ist eine geordnete Liste von SQL-Skripten (oder
Python-Funktionen ``fn(conn)`` fuer Datenbereinigungen); die
angewendete Nummer steht in ``PRAGMA user_version``. Neue Spalte = neue
Migration anhängen, nie im Feld herumbasteln.

Thread-Kontext: sqlite3-Verbindungen werden hier mit ``check_same_thread=
False`` geöffnet und über ein ``RLock`` serialisiert, damit WP5 (FastAPI-
Threads neben dem Event-Loop) dieselbe Instanz nutzen darf. Asynchrone
Aufrufer sollen die DB-Arbeit wie in ``sources/`` üblich in einen Thread
legen (``asyncio.to_thread``); innerhalb eines Threads ist alles sync.
"""

from __future__ import annotations

import json
import logging
import os
import sqlite3
import threading
import re
import time
from contextlib import contextmanager
from typing import Any, Callable, Iterable, Iterator

from ..model import SourceKind, Track

log = logging.getLogger(__name__)

_SCHEMA_VERSION = 2  # wird beim Hinzufügen von MIGRATION-Einträgen hochgezählt

_LEAKY_URL = re.compile(r"(?i)[?&](api_?key|token)=")


def _scrub_artwork(obj: Any) -> bool:
    """Rekursiv: Track-JSONs, deren ``artwork_url`` einen Schluessel traegt, auf den Proxy-Pfad
    (Jellyfin) umstellen bzw. leeren. True = etwas geaendert."""
    changed = False
    if isinstance(obj, dict):
        url = obj.get("artwork_url")
        if isinstance(url, str) and _LEAKY_URL.search(url):
            ref = str(obj.get("ref") or "")
            obj["artwork_url"] = _proxy_path(ref) if ref.startswith("jellyfin:") else ""
            changed = True
        for v in obj.values():
            changed = _scrub_artwork(v) or changed
    elif isinstance(obj, list):
        for v in obj:
            changed = _scrub_artwork(v) or changed
    return changed


def _proxy_path(ref: str) -> str:
    from urllib.parse import quote
    return "/api/v1/artwork/jellyfin:" + quote(ref.split(":", 1)[1], safe="")


def _migrate_scrub_jellyfin_keys(conn: sqlite3.Connection) -> None:
    """2: Jellyfin-ApiKey aus gespeicherten artwork_urls entfernen (Review-Fund 3)."""
    rows = conn.execute("SELECT ref, artwork_url, payload FROM tracks").fetchall()
    for row in rows:
        ref, url, payload = row[0], row[1] or "", row[2] or ""
        try:
            data = json.loads(payload)
        except (json.JSONDecodeError, TypeError):
            data = None
        changed = isinstance(data, dict) and _scrub_artwork(data)
        new_url = url
        if _LEAKY_URL.search(url):
            new_url = _proxy_path(ref) if ref.startswith("jellyfin:") else ""
        if changed or new_url != url:
            conn.execute("UPDATE tracks SET artwork_url = ?, payload = ? WHERE ref = ?",
                         (new_url, json.dumps(data, ensure_ascii=False) if changed else payload,
                          ref))
    for row in conn.execute("SELECT id, state FROM queue_state").fetchall():
        try:
            data = json.loads(row[1])
        except (json.JSONDecodeError, TypeError):
            continue
        if _scrub_artwork(data):
            conn.execute("UPDATE queue_state SET state = ? WHERE id = ?",
                         (json.dumps(data, ensure_ascii=False), row[0]))
    for row in conn.execute("SELECT key, value FROM settings").fetchall():
        try:
            data = json.loads(row[1])
        except (json.JSONDecodeError, TypeError):
            continue
        if _scrub_artwork(data):
            conn.execute("UPDATE settings SET value = ? WHERE key = ?",
                         (json.dumps(data, ensure_ascii=False), row[0]))


MIGRATIONS: tuple[str | Callable[[sqlite3.Connection], None], ...] = (
    # 1: Grundgerüst – Titel, Cache, Plays, Playlists, Einstellungen, Queue.
    """
    CREATE TABLE IF NOT EXISTS tracks (
        ref         TEXT PRIMARY KEY,
        source      TEXT NOT NULL,
        title       TEXT NOT NULL,
        artist      TEXT NOT NULL DEFAULT '',
        album       TEXT NOT NULL DEFAULT '',
        duration    REAL NOT NULL DEFAULT 0,
        artwork_url TEXT NOT NULL DEFAULT '',
        year        INTEGER,
        loudness    REAL,
        payload     TEXT NOT NULL,
        first_seen  REAL NOT NULL,
        last_seen   REAL NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_tracks_title  ON tracks(title);
    CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);

    CREATE TABLE IF NOT EXISTS cache_entries (
        ref      TEXT PRIMARY KEY,
        path     TEXT NOT NULL UNIQUE,
        size     INTEGER NOT NULL DEFAULT 0,
        pinned   INTEGER NOT NULL DEFAULT 0,
        last_used REAL NOT NULL DEFAULT 0,
        added_at  REAL NOT NULL DEFAULT 0,
        title    TEXT NOT NULL DEFAULT '',
        artist   TEXT NOT NULL DEFAULT '',
        source   TEXT NOT NULL DEFAULT '',
        loudness REAL
    );
    CREATE INDEX IF NOT EXISTS idx_cache_last_used ON cache_entries(last_used);

    CREATE TABLE IF NOT EXISTS plays (
        id        INTEGER PRIMARY KEY AUTOINCREMENT,
        ref       TEXT NOT NULL,
        title     TEXT NOT NULL DEFAULT '',
        artist    TEXT NOT NULL DEFAULT '',
        source    TEXT NOT NULL DEFAULT '',
        duration  REAL NOT NULL DEFAULT 0,
        seconds   REAL NOT NULL DEFAULT 0,
        skipped   INTEGER NOT NULL DEFAULT 0,
        played_at REAL NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_plays_ref       ON plays(ref);
    CREATE INDEX IF NOT EXISTS idx_plays_played_at ON plays(played_at);

    CREATE TABLE IF NOT EXISTS playlists (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        name       TEXT NOT NULL UNIQUE,
        created_at REAL NOT NULL,
        updated_at REAL NOT NULL
    );
    CREATE TABLE IF NOT EXISTS playlist_tracks (
        playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        position    INTEGER NOT NULL,
        ref         TEXT NOT NULL,
        added_at    REAL NOT NULL,
        PRIMARY KEY (playlist_id, position)
    );

    CREATE TABLE IF NOT EXISTS settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS queue_state (
        id         INTEGER PRIMARY KEY CHECK (id = 1),
        state      TEXT NOT NULL,
        updated_at REAL NOT NULL
    );
    """,
    # 2: Jellyfin-Schluessel aus gespeicherten Track-Payloads/Queue entfernen.
    _migrate_scrub_jellyfin_keys,
)


class Database:
    """Kohärenter Zugriff auf die Bibliotheks-Datei inkl. Wandern.

    Instanzen sind thread-sicher (RLock um jeden Zugriff) aber kein
    Vollblut-ORM: für Sonderfälle stehen ``query``/``execute`` offen.
    """

    def __init__(self, path: str) -> None:
        self.path = os.path.abspath(os.path.expanduser(path))
        parent = os.path.dirname(self.path)
        if parent:
            os.makedirs(parent, exist_ok=True)
        self._lock = threading.RLock()
        self._conn = sqlite3.connect(self.path, check_same_thread=False)
        self._conn.row_factory = sqlite3.Row
        with self._lock:
            self._conn.execute("PRAGMA foreign_keys = ON")
            self._conn.execute("PRAGMA journal_mode = WAL")
            self._migrate()

    # --------------------------------------------------------- Infrastruktur
    def _migrate(self) -> None:
        version = int(self._conn.execute("PRAGMA user_version").fetchone()[0])
        for num, sql in enumerate(MIGRATIONS, start=1):
            if num <= version:
                continue
            log.info("Datenbank-Wanderung %d/%d …", num, len(MIGRATIONS))
            if callable(sql):
                sql(self._conn)
            else:
                self._conn.executescript(sql)
            self._conn.execute(f"PRAGMA user_version = {num}")
            self._conn.commit()
        if version < len(MIGRATIONS):
            log.info("Datenbank jetzt auf Schema-Version %d.", len(MIGRATIONS))

    @contextmanager
    def _tx(self) -> Iterator[sqlite3.Cursor]:
        with self._lock:
            cur = self._conn.cursor()
            try:
                yield cur
                self._conn.commit()
            except Exception:
                self._conn.rollback()
                raise
            finally:
                cur.close()

    def close(self) -> None:
        with self._lock:
            self._conn.close()

    def query(self, sql: str, params: Iterable[Any] = ()) -> list[sqlite3.Row]:
        with self._lock:
            return self._conn.execute(sql, tuple(params)).fetchall()

    def query_one(self, sql: str,
                  params: Iterable[Any] = ()) -> sqlite3.Row | None:
        with self._lock:
            return self._conn.execute(sql, tuple(params)).fetchone()

    def execute(self, sql: str, params: Iterable[Any] = ()) -> int:
        """Ein einzelnes Statement; liefert ``rowcount`` zurück."""
        with self._tx() as cur:
            cur.execute(sql, tuple(params))
            return cur.rowcount

    def executescript(self, sql: str) -> None:
        with self._tx() as cur:
            cur.executescript(sql)

    # ------------------------------------------------------------ Titel (B2)
    def save_track(self, track: Track) -> None:
        """Suchtreffer/Details ablegen; mehrfach speichern ist ok (``last_seen``)."""
        now = time.time()
        ref = str(track.ref)
        payload = json.dumps(track.to_json(), ensure_ascii=False)
        with self._tx() as cur:
            cur.execute(
                """
                INSERT INTO tracks (ref, source, title, artist, album, duration,
                                    artwork_url, year, loudness, payload,
                                    first_seen, last_seen)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(ref) DO UPDATE SET
                    title = excluded.title,
                    artist = excluded.artist,
                    album = excluded.album,
                    duration = excluded.duration,
                    artwork_url = excluded.artwork_url,
                    year = excluded.year,
                    loudness = excluded.loudness,
                    payload = excluded.payload,
                    last_seen = excluded.last_seen
                """,
                (ref, track.ref.source.value, track.title, track.artist,
                 track.album, track.duration, track.artwork_url, track.year,
                 track.loudness_lufs, payload, now, now))

    def get_track(self, ref: str) -> Track | None:
        row = self.query_one("SELECT payload FROM tracks WHERE ref = ?", (ref,))
        if row is None:
            return None
        try:
            return Track.from_json(json.loads(row["payload"]))
        except (ValueError, TypeError, KeyError):
            log.warning("Track-Payload für %s kaputt – ignoriere ihn.", ref)
            return None

    def search_tracks(self, query: str, limit: int = 50) -> list[Track]:
        """Wortweise LIKE-Suche über Titel/Interpret/Album (C1-Historie und
        Playlists greifen darauf zurück, wenn eine Quelle offline ist)."""
        words = [w for w in (query or "").split() if w]
        if not words:
            return []
        clauses, params = [], []
        for w in words:
            like = f"%{_escape_like(w)}%"
            clauses.append(
                "(title LIKE ? ESCAPE '\\' OR artist LIKE ? ESCAPE '\\' "
                "OR album LIKE ? ESCAPE '\\')")
            params += [like, like, like]
        params.append(int(limit))
        rows = self.query(
            "SELECT payload FROM tracks WHERE " + " AND ".join(clauses)
            + " ORDER BY last_seen DESC LIMIT ?", params)
        out: list[Track] = []
        for row in rows:
            try:
                out.append(Track.from_json(json.loads(row["payload"])))
            except (ValueError, TypeError, KeyError):
                continue
        return out

    def track_refs_for_artist(self, artist: str, limit: int = 100) -> list[str]:
        rows = self.query(
            "SELECT ref FROM tracks WHERE artist LIKE ? ESCAPE '\\' "
            "ORDER BY last_seen DESC LIMIT ?",
            (f"%{_escape_like(artist)}%", int(limit)))
        return [str(r["ref"]) for r in rows]

    # -------------------------------------------------- Einstellungen (G1)
    def get_setting(self, key: str, default: Any = None) -> Any:
        row = self.query_one("SELECT value FROM settings WHERE key = ?", (key,))
        if row is None:
            return default
        try:
            return json.loads(row["value"])
        except (json.JSONDecodeError, TypeError):
            return row["value"]

    def set_setting(self, key: str, value: Any) -> None:
        self.execute(
            "INSERT INTO settings (key, value) VALUES (?, ?) "
            "ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            (key, json.dumps(value, ensure_ascii=False)))

    def all_settings(self) -> dict[str, Any]:
        out: dict[str, Any] = {}
        for row in self.query("SELECT key, value FROM settings"):
            try:
                out[row["key"]] = json.loads(row["value"])
            except (json.JSONDecodeError, TypeError):
                out[row["key"]] = row["value"]
        return out

    # --------------------------------------------------- Queue forter (B7)
    def save_queue_state(self, state: dict) -> None:
        self.execute(
            "INSERT INTO queue_state (id, state, updated_at) VALUES (1, ?, ?) "
            "ON CONFLICT(id) DO UPDATE SET state = excluded.state, "
            "updated_at = excluded.updated_at",
            (json.dumps(state, ensure_ascii=False), time.time()))

    def load_queue_state(self) -> dict | None:
        row = self.query_one("SELECT state FROM queue_state WHERE id = 1")
        if row is None:
            return None
        try:
            data = json.loads(row["state"])
            return data if isinstance(data, dict) else None
        except (json.JSONDecodeError, TypeError):
            return None

    def clear_queue_state(self) -> None:
        self.execute("DELETE FROM queue_state WHERE id = 1")


def _escape_like(text: str) -> str:
    """LIKE-Jocker aus Benutzer-Eingaben neutralisieren (ESCAPE '\\')."""
    return (text.replace("\\", "\\\\").replace("%", "\\%")
            .replace("_", "\\_"))


def source_kind_from_value(value: str) -> SourceKind | None:
    """``"jellyfin"`` -> ``SourceKind.JELLYFIN``; None bei unbekanntem Wert."""
    try:
        return SourceKind(value)
    except ValueError:
        return None
