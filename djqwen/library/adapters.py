"""Duenne Adapter: Bibliothek -> die schmalen Protokolle aus ``dj/protocols``.

WP3 (DJ-Gehirn) importiert besitzbedingt nicht aus ``library/``, sondern
definiert in ``djqwen/dj/protocols.py`` kleine Protokolle (``HistoryView``,
``StatsView``). Dieses Modul huellt ``History`` und ``Stats`` so ein, dass WP5
sie direkt an ``radio``/``moderator``/``assistant`` weitergeben kann::

    history_view = HistoryViewAdapter(history, db)
    stats_view = StatsViewAdapter(db)

Die Adapter sind read-only, sync und thread-sicher wie ihre Eltern (alle
Zugriffe serialisiert die DB); aus asyncio heraus per ``asyncio.to_thread``
aufrufen. Nach ``typing.Protocol`` erfuellen sie die Schnittstelle strukturell
– ein ``isinstance(x, HistoryView)`` (runtime_checkable) prueft nur die
Methodennamen, die hier alle vorhanden sind.
"""

from __future__ import annotations

from ..model import SourceKind, Track, TrackRef
from .db import Database, source_kind_from_value
from .history import History
from .stats import Stats


def _record_to_track(record, db: Database) -> Track:
    """PlayRecord -> Track: zuerst persistierter Payload, sonst die
    mitgeloggten Metadaten (Historie bleibt auch ohne Quellen-Kontakt lesbar)."""
    found = db.get_track(record.ref)
    if found is not None:
        return found
    kind = source_kind_from_value(record.source) or SourceKind.FILE
    return Track(ref=TrackRef(kind, _bare(record.ref)),
                 title=record.title, artist=record.artist,
                 duration=record.duration)


def _bare(ref: str) -> str:
    _, _, ident = ref.partition(":")
    return ident or ref


class HistoryViewAdapter:
    """``dj.protocols.HistoryView`` auf ``library.history.History``."""

    def __init__(self, history: History, db: Database) -> None:
        self.history = history
        self.db = db

    def recent(self, limit: int = 50) -> list[Track]:
        """Zuletzt gespielte Titel, neuster zuerst (doppelte Refs einmal)."""
        out: list[Track] = []
        seen: set[str] = set()
        for record in self.history.recent(limit * 3):
            if record.ref in seen:
                continue
            seen.add(record.ref)
            out.append(_record_to_track(record, self.db))
            if len(out) >= limit:
                break
        return out

    def last_played(self, ref_id: str) -> float | None:
        """Akzeptiert nackte Ids und volle ``quelle:id``-Referenzen."""
        return (self.history.last_played(ref_id)
                if ":" in ref_id else self.history.last_played_any(ref_id))

    def skip_rate(self, ref_id: str) -> float:
        plays = (self.history.play_count(ref_id)
                 if ":" in ref_id else self.history.play_count_any(ref_id))
        if plays <= 0:
            return 0.0
        skips = (self.history.skip_count(ref_id)
                 if ":" in ref_id else self.history.skip_count_any(ref_id))
        return min(1.0, skips / plays)


class StatsViewAdapter:
    """``dj.protocols.StatsView`` auf der ``plays``-Tabelle."""

    def __init__(self, db: Database) -> None:
        self.db = db

    def liked_refs(self) -> set[str]:
        rows = self.db.query(
            "SELECT ref FROM playlist_tracks JOIN playlists ON playlists.id = playlist_id "
            "WHERE playlists.name = ?", ("Favoriten",))
        return {str(row["ref"]) for row in rows}

    def artist_plays(self, artist: str) -> int:
        artist = (artist or "").strip()
        if not artist:
            return 0
        row = self.db.query_one(
            "SELECT COUNT(*) AS n FROM plays WHERE lower(artist) = lower(?)",
            (artist,))
        return int(row["n"]) if row else 0

    def top_artists(self, limit: int = 10) -> list[tuple[str, int]]:
        rows = Stats(self.db).top_artists(limit=max(1, int(limit)))
        return [(r.key, r.plays) for r in rows if r.key]
