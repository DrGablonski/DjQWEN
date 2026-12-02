"""Playlisten (WP2, B4) – geordnete Ref-Listen in der Bibliotheks-DB.

Nur die Track-Referenzen werden gespeichert, kein Vollkopie der Metadaten:
ein Playlist-Eintrag zeigt auf denselben ``Track`` wie die Quelle (bzw. auf
den Persist-Layer ``tracks``, wenn die Quelle gerade offline ist). Titel,
Dauer und Loudness aktualisiert die Quelle bei jedem Laden – tote Refs
überlebt die Liste, die API (WP5) markiert sie als unauffindbar.

Einzige, persönliche App: keine Besitzer-Spalte, Namen sind eindeutig.
Thread-Kontext: sync, serialisiert über die DB; asyncio-Seite nutzt
``asyncio.to_thread``.
"""

from __future__ import annotations

import json
import sqlite3
import time
from dataclasses import dataclass, field

from ..model import Track
from .db import Database


@dataclass(slots=True)
class PlaylistInfo:
    """Kopf einer Playlist ohne Titel-Details (Listenansicht)."""
    id: int
    name: str
    track_count: int = 0
    created_at: float = 0.0
    updated_at: float = 0.0


@dataclass(slots=True)
class Playlist:
    """Vollständige Playlist mit ihren Titeln in Reihenfolge."""
    id: int
    name: str
    tracks: list[Track] = field(default_factory=list)
    created_at: float = 0.0
    updated_at: float = 0.0

    @property
    def refs(self) -> list[str]:
        return [str(t.ref) for t in self.tracks]


class DuplicateName(Exception):
    """Name bereits vergeben (Namen sind eindeutig, kein Revox nachträglich)."""


class NotFound(Exception):
    """Playlist oder Position existiert nicht."""


class Playlists:
    """Anlegen, umbenennen, Titel pflegen – alles in der Bibliotheks-DB."""

    def __init__(self, db: Database) -> None:
        self.db = db

    # ------------------------------------------------------------ Bestand
    def list(self) -> list[PlaylistInfo]:
        rows = self.db.query(
            "SELECT p.id, p.name, p.created_at, p.updated_at, "
            "COUNT(pt.ref) AS n FROM playlists p "
            "LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id "
            "GROUP BY p.id ORDER BY lower(p.name)")
        return [PlaylistInfo(id=int(r["id"]), name=str(r["name"]),
                             track_count=int(r["n"] or 0),
                             created_at=float(r["created_at"] or 0),
                             updated_at=float(r["updated_at"] or 0))
                for r in rows]

    def get(self, playlist_id: int) -> Playlist | None:
        """Playlist mit aufgelösten Tracks; Refs ohne persistierte Metadaten
        (Quelle war nie erreichbar) werden übersprungen – die API markiert
        sie über ``refs``-Differenz als unauffindbar."""
        row = self.db.query_one(
            "SELECT * FROM playlists WHERE id = ?", (int(playlist_id),))
        if row is None:
            return None
        tracks: list[Track] = []
        for r in self.db.query(
                "SELECT t.payload FROM playlist_tracks pt "
                "LEFT JOIN tracks t ON t.ref = pt.ref "
                "WHERE pt.playlist_id = ? ORDER BY pt.position",
                (int(playlist_id),)):
            if not r["payload"]:
                continue
            try:
                tracks.append(Track.from_json(json.loads(r["payload"])))
            except (ValueError, TypeError, KeyError):
                continue
        return Playlist(id=int(row["id"]), name=str(row["name"]),
                        tracks=tracks, created_at=float(row["created_at"] or 0),
                        updated_at=float(row["updated_at"] or 0))

    def get_by_name(self, name: str) -> Playlist | None:
        row = self.db.query_one("SELECT id FROM playlists WHERE name = ?",
                                (name.strip(),))
        return self.get(int(row["id"])) if row else None

    # --------------------------------------------------------------- Pflege
    def create(self, name: str) -> PlaylistInfo:
        name = (name or "").strip()
        if not name:
            raise ValueError("Leerer Playlist-Name.")
        now = time.time()
        try:
            self.db.execute(
                "INSERT INTO playlists (name, created_at, updated_at) "
                "VALUES (?, ?, ?)", (name, now, now))
        except sqlite3.IntegrityError as exc:
            raise DuplicateName(name) from exc
        row = self.db.query_one(
            "SELECT id FROM playlists WHERE name = ?", (name,))
        return PlaylistInfo(id=int(row["id"]), name=name, track_count=0,
                            created_at=now, updated_at=now)

    def rename(self, playlist_id: int, name: str) -> None:
        name = (name or "").strip()
        if not name:
            raise ValueError("Leerer Playlist-Name.")
        try:
            changed = self.db.execute(
                "UPDATE playlists SET name = ?, updated_at = ? WHERE id = ?",
                (name, time.time(), int(playlist_id)))
        except sqlite3.IntegrityError as exc:
            raise DuplicateName(name) from exc
        if not changed:
            raise NotFound(f"Playlist {playlist_id}")

    def delete(self, playlist_id: int) -> bool:
        return self.db.execute("DELETE FROM playlists WHERE id = ?",
                               (int(playlist_id),)) > 0

    # -------------------------------------------------------------- Titel
    def add(self, playlist_id: int, ref: str, track: Track | None = None) -> int:
        """Titel ans Ende anhängen; gleicher Ref bleibt einfach nicht doppelt
        drin (Rückgabe: neue Position). Optionaler Track persistiert die
        Metadaten sofort in der ``tracks``-Tabelle."""
        ref = str(ref)
        if not ref:
            raise ValueError("Leere Referenz.")
        if track is not None and str(track.ref) != ref:
            raise ValueError("Track-Ref passt nicht zur übergebenen Ref.")
        if not self._exists(playlist_id):
            raise NotFound(f"Playlist {playlist_id}")
        if track is not None:
            self.db.save_track(track)
        pos_row = self.db.query_one(
            "SELECT COALESCE(MAX(position), -1) AS m FROM playlist_tracks "
            "WHERE playlist_id = ?", (int(playlist_id),))
        position = int(pos_row["m"]) + 1 if pos_row else 0
        dup = self.db.query_one(
            "SELECT position FROM playlist_tracks WHERE playlist_id = ? "
            "AND ref = ?", (int(playlist_id), ref))
        if dup is not None:
            return int(dup["position"])
        self.db.execute(
            "INSERT INTO playlist_tracks (playlist_id, position, ref, added_at) "
            "VALUES (?, ?, ?, ?)", (int(playlist_id), position, ref, time.time()))
        self._touch(playlist_id)
        return position

    def remove(self, playlist_id: int, position: int) -> bool:
        """Position löschen und die folgenden aufrücken lassen."""
        removed = self.db.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ? AND position = ?",
            (int(playlist_id), int(position)))
        if not removed:
            return False
        self.db.execute(
            "UPDATE playlist_tracks SET position = position - 1 "
            "WHERE playlist_id = ? AND position > ?",
            (int(playlist_id), int(position)))
        self._touch(playlist_id)
        return True

    def remove_ref(self, playlist_id: int, ref: str) -> int:
        """Alle Vorkommen einer Referenz entfernen; liefert Anzahl."""
        done = 0
        while self.db.execute(
                "DELETE FROM playlist_tracks WHERE playlist_id = ? AND ref = ? "
                "AND position = (SELECT MIN(position) FROM playlist_tracks "
                "WHERE playlist_id = ? AND ref = ?)",
                (int(playlist_id), str(ref), int(playlist_id), str(ref))):
            done += 1
        # Lücken schließen:
        rows = self.db.query(
            "SELECT position FROM playlist_tracks WHERE playlist_id = ? "
            "ORDER BY position", (int(playlist_id),))
        for new_pos, row in enumerate(rows):
            if int(row["position"]) != new_pos:
                self.db.execute(
                    "UPDATE playlist_tracks SET position = ? WHERE playlist_id = ? "
                    "AND position = ?", (new_pos, int(playlist_id),
                                         int(row["position"])))
        if done:
            self._touch(playlist_id)
        return done

    def move(self, playlist_id: int, position: int, new_position: int) -> None:
        """Titel umsortieren (Drop & Drag der UI, B4)."""
        if not self._exists(playlist_id):
            raise NotFound(f"Playlist {playlist_id}")
        rows = [str(r["ref"]) for r in self.db.query(
            "SELECT ref FROM playlist_tracks WHERE playlist_id = ? "
            "ORDER BY position", (int(playlist_id),))]
        n = len(rows)
        if not (0 <= int(position) < n):
            raise NotFound(f"Position {position} nicht in Playlist {playlist_id}")
        new_position = max(0, min(new_position, n - 1))
        ref = rows.pop(int(position))
        rows.insert(int(new_position), ref)
        self.db.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ?",
            (int(playlist_id),))
        now = time.time()
        for pos, ref_str in enumerate(rows):
            self.db.execute(
                "INSERT INTO playlist_tracks (playlist_id, position, ref, added_at)"
                " VALUES (?, ?, ?, ?)", (int(playlist_id), pos, ref_str, now))
        self._touch(playlist_id)

    # ------------------------------------------------------------- intern
    def _exists(self, playlist_id: int) -> bool:
        return self.db.query_one("SELECT 1 AS x FROM playlists WHERE id = ?",
                                 (int(playlist_id),)) is not None

    def _touch(self, playlist_id: int) -> None:
        self.db.execute("UPDATE playlists SET updated_at = ? WHERE id = ?",
                        (time.time(), int(playlist_id)))
