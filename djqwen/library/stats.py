"""Auswertungen über die Play-Historie (WP2, C6) – die Zahlengrundlage, die
WP3 (Auto-DJ-Gewichtung B5) und WP5 (Dashboard) brauchen, ohne dass die
selbst SQL tippen müssen.

Alle Methoden sind schreibfrei und read-only; Zeitraum-Filter arbeiten mit
``days``-Grenzen (0/None = gesamt). Thread-Kontext wie in ``history``: sync,
serialisiert über die DB, aus asyncio per ``asyncio.to_thread`` aufrufen.
"""

from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime, timedelta

from .db import Database


@dataclass(slots=True)
class StatRow:
    """Aggregierte Zeile: Kennung (ref bzw. Künstler),plays, skips, Sekunden."""
    key: str
    title: str = ""
    artist: str = ""
    plays: int = 0
    skips: int = 0
    seconds: float = 0.0


@dataclass(slots=True)
class LibraryStats:
    """Kompakter Gesamtüberblick für Statusseiten und Debug-Logs."""
    total_plays: int
    total_skips: int
    unique_tracks: int
    total_seconds: float
    first_play: float | None
    last_play: float | None


class Stats:
    """Liest Aggregate aus ``plays``; sortiert nach Plays, Skips oder Zeit."""

    def __init__(self, db: Database) -> None:
        self.db = db

    # --------------------------------------------------------- Top-Listen
    def top_tracks(self, limit: int = 10, days: float | None = None) -> list[StatRow]:
        where, params = _since_clause(days)
        where += " AND " if where else " WHERE "
        params.append(int(limit))
        rows = self.db.query(
            "SELECT ref, MAX(title) AS title, MAX(artist) AS artist, "
            "COUNT(*) AS plays, SUM(skipped) AS skips, SUM(seconds) AS secs FROM plays "
            + where + "ref IS NOT NULL GROUP BY ref "
            "ORDER BY plays DESC, MAX(played_at) DESC LIMIT ?", params)
        return [_row(r) for r in rows]

    def top_artists(self, limit: int = 10,
                    days: float | None = None) -> list[StatRow]:
        where, params = _since_clause(days)
        where += " AND " if where else " WHERE "
        params.append(int(limit))
        rows = self.db.query(
            "SELECT artist AS key, '' AS title, artist, "
            "COUNT(*) AS plays, SUM(skipped) AS skips, SUM(seconds) AS secs FROM plays "
            + where + "TRIM(artist) <> '' GROUP BY artist "
            "ORDER BY plays DESC LIMIT ?", params)
        return [_row(r, key_field="key") for r in rows]

    # --------------------------------------------------------- Skip-Quote
    def skip_rates(self, limit: int = 10,
                   days: float | None = None) -> list[StatRow]:
        """Titel mit den meisten Skips (mindestens zwei Wiedergaben, sonst
        rauscht jeder einmalige Abbruch durch die Liste)."""
        where, params = _since_clause(days)
        where += " AND " if where else " WHERE "
        params.append(int(limit))
        rows = self.db.query(
            "SELECT ref, MAX(title) AS title, MAX(artist) AS artist, "
            "COUNT(*) AS plays, SUM(skipped) AS skips, SUM(seconds) AS secs FROM plays "
            + where + "ref IS NOT NULL GROUP BY ref HAVING SUM(skipped) >= 2 "
            "ORDER BY SUM(skipped) DESC, COUNT(*) ASC LIMIT ?", params)
        return [_row(r) for r in rows]

    # ------------------------------------------------------- Vernachlässigt
    def long_unheard(self, days: float = 30, limit: int = 20) -> list[StatRow]:
        """Zuletzt lang nicht gespielte Titel: mindestens einmal gespielt,
        aber seit ``days`` Tagen nicht mehr – Futter für den Auto-DJ (B5)."""
        cutoff = (datetime.now() - timedelta(days=days)).timestamp()
        rows = self.db.query(
            "SELECT ref, MAX(title) AS title, MAX(artist) AS artist, "
            "COUNT(*) AS plays, SUM(skipped) AS skips, SUM(seconds) AS secs "
            "FROM plays WHERE ref IS NOT NULL "
            "GROUP BY ref HAVING MAX(played_at) < ? "
            "ORDER BY MAX(played_at) ASC LIMIT ?", (cutoff, int(limit)))
        return [_row(r) for r in rows]

    # ------------------------------------------------------------- Gesamt
    def summary(self, days: float | None = None) -> LibraryStats:
        where, params = _since_clause(days)
        row = self.db.query_one(
            "SELECT COUNT(*) AS plays, COALESCE(SUM(skipped), 0) AS skips, "
            "COUNT(DISTINCT ref) AS tracks, COALESCE(SUM(seconds), 0) AS secs, "
            "MIN(played_at) AS first_at, MAX(played_at) AS last_at FROM plays "
            + where.rstrip(), params)
        if row is None:
            return LibraryStats(0, 0, 0, 0.0, None, None)
        return LibraryStats(
            total_plays=int(row["plays"] or 0),
            total_skips=int(row["skips"] or 0),
            unique_tracks=int(row["tracks"] or 0),
            total_seconds=float(row["secs"] or 0),
            first_play=float(row["first_at"]) if row["first_at"] else None,
            last_play=float(row["last_at"]) if row["last_at"] else None)


def _since_clause(days: float | None) -> tuple[str, list[object]]:
    if not days or days <= 0:
        return "", []
    cutoff = (datetime.now() - timedelta(days=days)).timestamp()
    return "WHERE played_at >= ?", [cutoff]


def _row(r, key_field: str = "ref") -> StatRow:
    return StatRow(key=str(r[key_field] or ""), title=str(r["title"] or ""),
                   artist=str(r["artist"] or ""), plays=int(r["plays"] or 0),
                   skips=int(r["skips"] or 0), seconds=float(r["secs"] or 0))
