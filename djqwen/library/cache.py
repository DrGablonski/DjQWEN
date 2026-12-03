"""Dauer-Cache für heruntergeladene Titel (WP2, C2/C3).

Ziel: Ein YouTube-Titel, der einmal geladen wurde, ist beim nächsten Mal
sofort da – auch nach App-Neustart – und die Playlist-Planung kann aus dem
Cache spielen, solange die Quelle offline ist. Der Cache ist gleichzeitig
die Spielquelle „lokal“ für den Resolver (C3-Kette jellyfin → cache → youtube).

Aufbau: Dateien liegen in einem Verzeichnis (Default-Ort setzt WP5, z. B.
``…/DjQwen/cache``), der Index in derselben SQLite-Datenbank wie alles andere
(Tabelle ``cache_entries``, see db.py). Dateiname: gehärtete Referenz-Id,
damit dieselbe Quelle nie doppelt liegt.

LRU (C2): Beim Überschreiten des Größenlimits (Default 20 GB) werden die am
längsten unbenutzten Einträge zuerst gelöscht; ``pinned`` (Lieblingssongs,
die der Nutzer festhalten will) bleiben immer heilig. Das Anheften übernimmt
WP5 per API, hier gibt es ``set_pinned``.

Thread-Kontext: alle Methoden sind sync und sicher über mehrere Threads
(DB-seitig serialisiert); asyncio-Aufrufer nutzen ``asyncio.to_thread``.
Aufräum-Aktionen (``prune``/``sweep_orphans``) am besten beim Start, bevor
die Wiedergabe losläuft.
"""

from __future__ import annotations

import hashlib
import logging
import os
import re
import time
from dataclasses import dataclass

from ..model import SourceKind, Track, TrackRef
from .db import Database

log = logging.getLogger(__name__)

GIBIBYTE = 1024 * 1024 * 1024


@dataclass(slots=True)
class CacheSettings:
    """Cache-Größe und Ablageort mit Defaults; WP5-reichbar per Env."""
    directory: str = ""                 # leer -> unterhalb des DB-Pfads/cache
    max_bytes: int = 20 * GIBIBYTE      # C2-Deckel; 0 = unbegrenzt


@dataclass(slots=True)
class CacheEntry:
    """Ein Index-Eintrag: Wo liegt die Datei, wie groß, zuletzt wann benutzt?"""
    ref: str
    path: str
    size: int
    pinned: bool
    last_used: float
    added_at: float
    title: str = ""
    artist: str = ""
    source: str = ""
    loudness: float | None = None

    @classmethod
    def from_row(cls, row) -> "CacheEntry":
        loud = row["loudness"]
        return cls(ref=str(row["ref"]), path=str(row["path"]),
                   size=int(row["size"] or 0), pinned=bool(row["pinned"]),
                   last_used=float(row["last_used"] or 0),
                   added_at=float(row["added_at"] or 0),
                   title=str(row["title"] or ""),
                   artist=str(row["artist"] or ""),
                   source=str(row["source"] or ""),
                   loudness=float(loud) if loud is not None else None)


class CacheIndex:
    """Datei-Abeil und Index in einem; erfüllt das ``sources.youtube.CachePort``
    -Protokoll (lookup/touch/add) und bietet darüber die Bibliothek-Methoden."""

    def __init__(self, db: Database, settings: CacheSettings | None = None) -> None:
        self.db = db
        self.settings = settings or CacheSettings()
        self.directory = self.settings.directory or os.path.join(
            os.path.dirname(db.path), "cache")
        os.makedirs(self.directory, exist_ok=True)

    # ------------------------------------------------------------- Port-API
    def lookup(self, ref: str) -> str | None:
        """Pfad zum zwischengespeicherten Titel oder None (löscht tote Einträge)."""
        row = self.db.query_one(
            "SELECT path FROM cache_entries WHERE ref = ?", (ref,))
        if row is None:
            return None
        path = str(row["path"])
        if not os.path.isfile(path):
            log.info("Cache-Eintrag %s zeigt ins Leere – fallt raus.", ref)
            self.db.execute("DELETE FROM cache_entries WHERE ref = ?", (ref,))
            return None
        return path

    def touch(self, ref: str) -> bool:
        """Benutzung dokumentieren (für LRU-Reihenfolge)."""
        return self.db.execute(
            "UPDATE cache_entries SET last_used = ? WHERE ref = ?",
            (time.time(), ref)) > 0

    def add(self, ref: str, path: str, *, title: str = "", artist: str = "",
            source: str = "", loudness_lufs: float | None = None) -> str:
        """Frisch geladene Datei in den Cache überführen.

        Verschiebt sie ins Cache-Verzeichnis (gleicher Name wie der
        Zielpfad, überschreibt Gleiches) und schreibt den Index. Gibt den
        endgültigen Pfad zurück; aufräumpflichtige Duplikate werden ersetzt.
        """
        src = os.path.abspath(path)
        if not os.path.isfile(src):
            raise FileNotFoundError(f"Cache-Übernahme: Datei fehlt: {path}")
        try:
            size = os.path.getsize(src)
        except OSError:
            size = 0
        dest = self.dest_path(ref, src)
        if os.path.abspath(dest) != src:
            if os.path.exists(dest):
                os.remove(dest)
            try:
                os.rename(src, dest)
            except OSError:
                import shutil
                shutil.copy2(src, dest)
                os.remove(src)
        now = time.time()
        self.db.execute(
            """
            INSERT INTO cache_entries (ref, path, size, pinned, last_used,
                                       added_at, title, artist, source, loudness)
            VALUES (?, ?, ?, 0, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(ref) DO UPDATE SET
                path = excluded.path, size = excluded.size,
                last_used = excluded.last_used, title = excluded.title,
                artist = excluded.artist, source = excluded.source,
                loudness = excluded.loudness
            """,
            (ref, dest, size, now, now, title, artist, source, loudness_lufs))
        return dest

    # -------------------------------------------------------- Bibliothek-API
    def get(self, ref: str) -> CacheEntry | None:
        row = self.db.query_one(
            "SELECT * FROM cache_entries WHERE ref = ?", (ref,))
        return CacheEntry.from_row(row) if row else None

    def entries(self) -> list[CacheEntry]:
        rows = self.db.query("SELECT * FROM cache_entries ORDER BY added_at DESC")
        return [CacheEntry.from_row(r) for r in rows]

    def total_bytes(self) -> int:
        row = self.db.query_one(
            "SELECT COALESCE(SUM(size), 0) AS s FROM cache_entries")
        return int(row["s"]) if row else 0

    def set_pinned(self, ref: str, pinned: bool) -> bool:
        return self.db.execute(
            "UPDATE cache_entries SET pinned = ? WHERE ref = ?",
            (1 if pinned else 0, ref)) > 0

    def delete(self, ref: str, *, force: bool = False) -> bool:
        """Eintrag und Datei entfernen; gepinnte nur, wenn ``force``."""
        entry = self.get(ref)
        if entry is None:
            return False
        if entry.pinned and not force:
            return False
        try:
            os.remove(entry.path)
        except FileNotFoundError:
            pass
        except OSError:
            log.exception("Cachedatei %s nicht löschbar", entry.path)
        self.db.execute("DELETE FROM cache_entries WHERE ref = ?", (ref,))
        return True

    def search(self, query: str, limit: int = 20) -> list[Track]:
        """Cache-Titel als Tracks – damit der Resolver ohne Quelle abspielen kann.

        Die Tracks bekommen den Quellen-Kontext des Downloads (meist YouTube)
        und ``extra.cached = True``; die Engine kann sofort die lokale Datei
        öffnen (``Playable.location`` = Pfad).
        """
        words = [w for w in (query or "").split() if w]
        params: list[object] = []
        where = ""
        if words:
            clauses = []
            for w in words:
                like = f"%{_escape_like(w)}%"
                clauses.append("(title LIKE ? ESCAPE '\\' OR artist LIKE ? ESCAPE '\\')")
                params += [like, like]
            where = "WHERE (" + " AND ".join(clauses) + ") AND "
        params.append(int(limit))
        rows = self.db.query(
            "SELECT * FROM cache_entries " + where
            + "size > 0 ORDER BY last_used DESC LIMIT ?", params)
        out: list[Track] = []
        for row in rows:
            entry = CacheEntry.from_row(row)
            kind = _kind(entry.source)
            if kind is None or not os.path.isfile(entry.path):
                continue
            out.append(Track(
                ref=TrackRef(kind, _bare_id(entry.ref)),
                title=entry.title or os.path.splitext(
                    os.path.basename(entry.path))[0],
                artist=entry.artist,
                loudness_lufs=entry.loudness,
                extra={"cached": True, "path": entry.path}))
        return out

    def track_for_ref(self, ref: str) -> Track | None:
        hits = [t for t in self.entries() if t.ref == ref]
        if not hits:
            return None
        entry = hits[0]
        kind = _kind(entry.source)
        if kind is None:
            return None
        return Track(ref=TrackRef(kind, _bare_id(ref)), title=entry.title,
                     artist=entry.artist, loudness_lufs=entry.loudness,
                     extra={"cached": True, "path": entry.path})

    # ------------------------------------------------------------ Aufräumen
    def prune(self, target_bytes: int | None = None) -> list[str]:
        """LRU: so lange die heilig-unangetasteten Kleinsten löschen, bis das
        Limit (oder ein Zielwert) wieder eingehalten wird. Gibt gelöschte
        Pfade zurück. Gibt nie einen Pin auf."""
        limit = self.settings.max_bytes if target_bytes is None else target_bytes
        deleted: list[str] = []
        if limit <= 0:
            return deleted
        total = self.total_bytes()
        if total <= limit:
            return deleted
        rows = self.db.query(
            "SELECT * FROM cache_entries WHERE pinned = 0 ORDER BY last_used ASC")
        for row in rows:
            if total <= limit:
                break
            entry = CacheEntry.from_row(row)
            try:
                os.remove(entry.path)
            except FileNotFoundError:
                pass
            except OSError:
                log.exception("LRU-Löschzugriff auf %s fehlgeschlagen", entry.path)
                continue
            self.db.execute("DELETE FROM cache_entries WHERE ref = ?", (entry.ref,))
            total -= entry.size
            deleted.append(entry.path)
        if deleted:
            log.info("Cache verkleinert: %d Dateien, jetzt %s Byte.",
                     len(deleted), total)
        return deleted

    def sweep_orphans(self) -> list[str]:
        """Dateien im Cache-Verzeichnis ohne Indexeintrag löschen (Überreste
        aus abgestürzten Downloads). Gibt gelöschte Pfade zurück."""
        known = {os.path.abspath(e.path) for e in self.entries()}
        removed: list[str] = []
        try:
            names = os.listdir(self.directory)
        except OSError:
            return removed
        for name in names:
            path = os.path.abspath(os.path.join(self.directory, name))
            if not os.path.isfile(path) or path in known:
                continue
            try:
                os.remove(path)
                removed.append(path)
            except OSError:
                log.warning("Orphan-Datei %s nicht löschbar (belegt?).", path)
        if removed:
            log.info("Cache aufgeräumt: %d Orphan-Dateien entfernt.", len(removed))
        return removed

    # ----------------------------------------------------------- Dateiname
    def dest_path(self, ref: str, src_path: str = "") -> str:
        """Deterministischer Zielname: Referenz gehärtet, Endung erhalten."""
        stem = _safe_name(ref)
        ext = os.path.splitext(src_path)[1].lower() or _ext_for(ref)
        return os.path.join(self.directory, stem + ext)


def _safe_name(ref: str) -> str:
    """TrackRef-String in einen ungefährlichen Dateinamen überführen."""
    cleaned = re.sub(r"[^A-Za-z0-9._-]+", "_", ref.strip()).strip("._")
    if len(cleaned) > 120 or cleaned != ref.strip():
        digest = hashlib.sha1(ref.encode("utf-8")).hexdigest()[:10]
        cleaned = f"{cleaned[:100]}-{digest}"
    return cleaned or hashlib.sha1(ref.encode("utf-8")).hexdigest()


def _ext_for(ref: str) -> str:
    return ".m4a" if ref.lower().startswith("youtube:") else ".bin"


def _kind(value: str) -> SourceKind | None:
    try:
        return SourceKind(value or "youtube")
    except ValueError:
        return None


def _bare_id(ref: str) -> str:
    _, _, ident = ref.partition(":")
    return ident or ref


def _escape_like(text: str) -> str:
    return (text.replace("\\", "\\\\").replace("%", "\\%")
            .replace("_", "\\_"))
