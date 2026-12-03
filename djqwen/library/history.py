"""Play-Historie (WP2, C1) – was lief, als letztes, wie oft, mit Skip?

Eine Zeile pro Wiedergabe in der Tabelle ``plays``: Referenz, die angezeigten
Metadaten (damit die Historie auch nach dem Löschen einer Quelle lesbar
bleibt), gespielte Sekunden und ein Skip-Flag. Daraus speisen sich
``library.stats`` (C6) und die „Zuletzt gespielt“-API (C1); die
Auto-DJ-Gewichtung (B5) liest später dieselben Daten.

Thread-Kontext: sync und über die DB serialisiert; asyncio-Aufrufer
(FFmpeg-Engine im Loop) wrappen mit ``asyncio.to_thread`` – der
PlayerController (WP3) ruft ``log`` ohnehin nur am Track-Ende auf, dort stört
ein Thread-Hopper nicht.
"""

from __future__ import annotations

import time
from dataclasses import dataclass

from ..model import Track
from .db import Database


def _like_escape(value: str) -> str:
    """LIKE-Metazeichen escapen (Standard-Escape in SQLite ist ``\\``)."""
    return (value.replace("\\", "\\\\").replace("%", "\\%")
            .replace("_", "\\_"))


@dataclass(slots=True)
class PlayRecord:
    """Ein Eintrag der Wiedergabe-Historie (eine Runde im Player)."""
    ref: str
    title: str
    artist: str
    source: str
    duration: float
    seconds: float
    skipped: bool
    played_at: float


class History:
    """Schreib- und Lesender Zugriff auf ``plays`` – für WP3 (mitschreiben)
    und WP5 (Anzeige)."""

    def __init__(self, db: Database) -> None:
        self.db = db

    def log(self, track: Track, *, seconds: float = 0.0,
            skipped: bool = False, played_at: float | None = None) -> None:
        """Eine Wiedergabe buchen; ``seconds`` = tatsächlich gespielt (Skip-
        Anteil für C6), ``skipped`` vom User gesetzt (Next/Abort)."""
        self.log_ref(
            str(track.ref), title=track.title, artist=track.artist,
            source=track.ref.source.value, duration=track.duration,
            seconds=seconds, skipped=skipped, played_at=played_at)

    def log_ref(self, ref: str, *, title: str = "", artist: str = "",
                source: str = "", duration: float = 0.0, seconds: float = 0.0,
                skipped: bool = False, played_at: float | None = None) -> None:
        self.db.execute(
            """
            INSERT INTO plays (ref, title, artist, source, duration, seconds,
                               skipped, played_at)
            VALUES (?, ?, ?, ?, ?, ?, ?, ?)
            """,
            (ref, title, artist, source, duration, max(0.0, seconds),
             1 if skipped else 0,
             played_at if played_at is not None else time.time()))

    # ------------------------------------------------------------------ lesen
    def recent(self, limit: int = 50, *, offset: int = 0,
               only_completed: bool = False) -> list[PlayRecord]:
        """Neueste zuerst; ``only_completed`` blendet Skips aus (C1-Umschalter)."""
        where = "WHERE skipped = 0" if only_completed else ""
        rows = self.db.query(
            "SELECT * FROM plays " + where + " ORDER BY played_at DESC, id DESC "
            "LIMIT ? OFFSET ?", (int(limit), int(offset)))
        return [_record(r) for r in rows]

    def last_played(self, ref: str) -> float | None:
        row = self.db.query_one(
            "SELECT played_at FROM plays WHERE ref = ? ORDER BY played_at DESC, "
            "id DESC LIMIT 1", (ref,))
        return float(row["played_at"]) if row else None

    # ------------------------------------------------- nackte Id-Varianten
    # Der DJ-Gehirn-Adapter (dj.protocols.HistoryView) kennt oft nur die
    # Quellen-Id ohne Praefix – diese Varianten zaehlen ueber alle Quellen.

    def last_played_any(self, bare_id: str) -> float | None:
        row = self.db.query_one(
            "SELECT played_at FROM plays WHERE ref = ? OR ref LIKE ? ESCAPE '\\' "
            "ORDER BY played_at DESC, id DESC LIMIT 1",
            (bare_id, "%:" + _like_escape(bare_id)))
        return float(row["played_at"]) if row else None

    def play_count_any(self, bare_id: str, *, include_skips: bool = True) -> int:
        where = "" if include_skips else "AND skipped = 0 "
        row = self.db.query_one(
            "SELECT COUNT(*) AS n FROM plays WHERE (ref = ? OR ref LIKE ? ESCAPE '\\') "
            + where, (bare_id, "%:" + _like_escape(bare_id)))
        return int(row["n"]) if row else 0

    def skip_count_any(self, bare_id: str) -> int:
        row = self.db.query_one(
            "SELECT COUNT(*) AS n FROM plays WHERE (ref = ? OR ref LIKE ? ESCAPE '\\') "
            "AND skipped = 1", (bare_id, "%:" + _like_escape(bare_id)))
        return int(row["n"]) if row else 0

    def play_count(self, ref: str, *, include_skips: bool = True) -> int:
        where = "" if include_skips else "AND skipped = 0 "
        row = self.db.query_one(
            "SELECT COUNT(*) AS n FROM plays WHERE ref = ? " + where, (ref,))
        return int(row["n"]) if row else 0

    def skip_count(self, ref: str) -> int:
        row = self.db.query_one(
            "SELECT COUNT(*) AS n FROM plays WHERE ref = ? AND skipped = 1",
            (ref,))
        return int(row["n"]) if row else 0

    def last_track(self) -> PlayRecord | None:
        hits = self.recent(1)
        return hits[0] if hits else None

    def clear(self, *, before: float | None = None) -> int:
        """Historie leeren (oder alles vor einem Zeitstempel); liefert Anzahl."""
        if before is None:
            return self.db.execute("DELETE FROM plays")
        return self.db.execute("DELETE FROM plays WHERE played_at < ?", (before,))


def _record(row) -> PlayRecord:
    return PlayRecord(ref=str(row["ref"]), title=str(row["title"] or ""),
                      artist=str(row["artist"] or ""),
                      source=str(row["source"] or ""),
                      duration=float(row["duration"] or 0),
                      seconds=float(row["seconds"] or 0),
                      skipped=bool(row["skipped"]),
                      played_at=float(row["played_at"] or 0))
