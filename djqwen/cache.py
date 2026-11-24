"""Dauer-Cache für heruntergeladene Titel (C2/C3).

Anders als das Vorbild (MusikBotMatrix), das nach jeder Wiedergabe löscht,
bleiben fertige Dateien hier in ``cache_dir`` liegen und werden beim nächsten
Mal daraus sofort gespielt – ohne erneuten Download.

Der Index liegt in einer SQLite-Datei (``cache.sqlite3``) direkt im Cache-Ordner
und führt je Titel: Titel, Interpret, Pfad, Quelle, Größe, Zugriffszeit und das
„Behalten“-Pin. Ist das Größenlimit ``cache_max_mb`` erreicht (0 = unbegrenzt),
räumt ``prune()`` nach dem LRU-Prinzip auf; gepinnte Titel bleiben immer liegen.
"""

from __future__ import annotations

import logging
import os
import re
import shutil
import sqlite3
import threading
from dataclasses import dataclass

from .util import now_int

log = logging.getLogger(__name__)

_SAFE = re.compile(r"[^A-Za-z0-9._-]+")

SCHEMA = """
CREATE TABLE IF NOT EXISTS cache (
    key         TEXT PRIMARY KEY,
    title       TEXT NOT NULL DEFAULT '',
    artist      TEXT NOT NULL DEFAULT '',
    path        TEXT NOT NULL DEFAULT '',
    source      TEXT NOT NULL DEFAULT '',
    video       INTEGER NOT NULL DEFAULT 0,
    size        INTEGER NOT NULL DEFAULT 0,
    accessed_at INTEGER NOT NULL DEFAULT 0,
    pinned      INTEGER NOT NULL DEFAULT 0
);
"""


@dataclass
class CacheEntry:
    key: str
    title: str = ""
    artist: str = ""
    path: str = ""
    source: str = ""      # Anbieter-Kürzel aus dem Titel-Schluessel, z. B. "youtube"
    video: bool = False   # Datei hat echte Videodaten (nicht nur ein Coverbild)
    size: int = 0
    accessed_at: int = 0  # letzte Nutzung – Basis fuer die LRU-Aufräumung
    pinned: bool = False  # „Behalten“: von der Aufräumung ausgenommen

    @property
    def playable(self) -> bool:
        return bool(self.path) and os.path.exists(self.path)


class SongCache:
    """Datei-Bestand + SQLite-Index für den Dauer-Cache in ``cache_dir``."""

    def __init__(self, cache_dir: str, max_mb: int = 0) -> None:
        self.cache_dir = os.path.abspath(cache_dir)
        self.max_mb = max(0, int(max_mb))
        os.makedirs(self.cache_dir, exist_ok=True)
        self._lock = threading.RLock()
        self.db = sqlite3.connect(os.path.join(self.cache_dir, "cache.sqlite3"),
                                  check_same_thread=False)
        self.db.row_factory = sqlite3.Row
        self.db.executescript(SCHEMA)
        self.db.commit()
        self.sweep_orphans()

    # ------------------------------------------------------------ intern
    @staticmethod
    def _safe_name(key: str) -> str:
        """Dateistamm zum Titel-Schluessel (wie beim Download in ytdl.py)."""
        return _SAFE.sub("_", key)[:120]

    def _remove_row(self, key: str, path: str = "") -> None:
        if path:
            try:
                os.remove(path)
            except FileNotFoundError:
                pass
            except OSError:
                log.warning("Cache-Datei lässt sich nicht löschen: %s", path, exc_info=True)
        self.db.execute("DELETE FROM cache WHERE key = ?", (key,))
        self.db.commit()

    def _to_entry(self, row) -> CacheEntry:
        return CacheEntry(key=row["key"], title=row["title"], artist=row["artist"],
                          path=row["path"], source=row["source"], video=bool(row["video"]),
                          size=int(row["size"]), accessed_at=int(row["accessed_at"]),
                          pinned=bool(row["pinned"]))

    # ------------------------------------------------------------- Einstieg
    def add(self, key: str, path: str, *, title: str = "", artist: str = "",
            source: str = "", video: bool = False) -> str:
        """Frisch fertiggestellte Datei in den Cache übernehmen.

        Die Datei wird aus ihrem bisherigen Ort (meist ``tmp_dir``) hierher
        verschoben und im Index erfasst; ein erneuter Download desselben Titels
        ersetzt die alte Datei, erhält aber ein bestehendes Pin. Gibt den
        endgültigen Pfad zurück."""
        path = os.path.abspath(path)
        if not os.path.exists(path):
            raise FileNotFoundError(path)
        ext = os.path.splitext(path)[1].lower()
        dest = os.path.join(self.cache_dir, self._safe_name(key) + ext)
        with self._lock:
            if dest != path:
                try:                       # neue Datei gewinnt
                    os.remove(dest)
                except FileNotFoundError:
                    pass
                try:
                    shutil.move(path, dest)
                except OSError:              # anderes Dateisystem o. ä.: kopieren
                    shutil.copy2(path, dest)
                    try:
                        os.remove(path)
                    except OSError:
                        pass
            self.db.execute(
                """INSERT INTO cache (key,title,artist,path,source,video,size,accessed_at,pinned)
                   VALUES (?,?,?,?,?,?,?,?,?)
                   ON CONFLICT(key) DO UPDATE SET title=excluded.title, artist=excluded.artist,
                       path=excluded.path, source=excluded.source, video=excluded.video,
                       size=excluded.size, accessed_at=excluded.accessed_at""",
                (key, title, artist, dest, source, int(video),
                 os.path.getsize(dest), now_int(), 0))
            self.db.commit()
            self.prune()                   # Limit bleibt auch nach dem Einfügen eingehalten
            return dest

    def lookup(self, key: str, want_video: bool = False) -> str | None:
        """Cached-Datei zum Titel – setzt den Zugriffshinweis für LRU – sonst None.

        Ohne Video-Anspruch reicht jede gecachte Datei; mit werden nur Dateien
        mit echten Videodaten returned (Audio-Cache trifft dann nicht)."""
        with self._lock:
            row = self.db.execute("SELECT path, video FROM cache WHERE key = ?", (key,)).fetchone()
            if row is None or (want_video and not row["video"]):
                return None
            if not os.path.exists(row["path"]):
                self._remove_row(key)       # extern gelöscht: Index nachziehen
                return None
            self.db.execute("UPDATE cache SET accessed_at = ? WHERE key = ?", (now_int(), key))
            self.db.commit()
            return row["path"]

    def find(self, key: str) -> CacheEntry | None:
        """Indexeintrag ohne Zugriffsmeldung (Prüfen, Anzeigen); None, wenn unbekannt."""
        with self._lock:
            row = self.db.execute("SELECT * FROM cache WHERE key = ?", (key,)).fetchone()
            return None if row is None else self._to_entry(row)

    def touch(self, key: str) -> bool:
        """Nutzung merken (LRU-Frische), ohne die Datei anzufassen."""
        with self._lock:
            cur = self.db.execute("UPDATE cache SET accessed_at = ? WHERE key = ?",
                                  (now_int(), key))
            self.db.commit()
            return cur.rowcount > 0

    # --------------------------------------------------------- Verwaltung
    def entries(self) -> list[CacheEntry]:
        """Alle Einträge, frisch genutzte zuerst (Liste der Downloads im Fenster)."""
        with self._lock:
            rows = self.db.execute(
                "SELECT * FROM cache ORDER BY accessed_at DESC, key ASC").fetchall()
            return [self._to_entry(r) for r in rows]

    def set_pinned(self, key: str, pinned: bool = True) -> bool:
        """„Behalten“-Flag setzen/löschen; False, wenn der Titel unbekannt ist."""
        with self._lock:
            cur = self.db.execute("UPDATE cache SET pinned = ? WHERE key = ?",
                                  (int(bool(pinned)), key))
            self.db.commit()
            return cur.rowcount > 0

    def delete(self, key: str) -> bool:
        """Einzelnen Titel entfernen: Datei löschen und Indexeintrag abziehen."""
        with self._lock:
            row = self.db.execute("SELECT path FROM cache WHERE key = ?", (key,)).fetchone()
            if row is None:
                return False
            self._remove_row(key, row["path"])
            return True

    def total_bytes(self) -> int:
        with self._lock:
            return int(self.db.execute("SELECT COALESCE(SUM(size), 0) FROM cache").fetchone()[0])

    def prune(self) -> int:
        """LRU-Aufräumen bis cache_max_mb (0 = unbegrenzt); gibt Anzahl Löschungen zurück.

        Gepinnte Titel bleiben immer liegen – ist nur noch Gepinntes über dem
        Limit, wird nicht weiter gelöscht. Verwaiste Indexzeilen (Datei extern
        gelöscht) werden vorher bereinigt."""
        with self._lock:
            for row in self.db.execute("SELECT key, path FROM cache").fetchall():
                if not os.path.exists(row["path"]):
                    self.db.execute("DELETE FROM cache WHERE key = ?", (row["key"],))
            self.db.commit()
            if self.max_mb <= 0:
                return 0
            limit = self.max_mb * 1024 * 1024
            n = 0
            while self.total_bytes() > limit:
                row = self.db.execute(
                    "SELECT key, path FROM cache WHERE pinned = 0 "
                    "ORDER BY accessed_at ASC, key ASC LIMIT 1").fetchone()
                if row is None:
                    break                   # alles gepinnt: enger geht es nicht
                self._remove_row(row["key"], row["path"])
                n += 1
            if n:
                log.info("Cache aufgeräumt: %d Titel gelöscht, noch %.1f MB",
                         n, self.total_bytes() / 1e6)
            return n

    def sweep_orphans(self) -> int:
        """Dateien im Cache-Ordner ohne Indexeintrag entfernen (Absturz-/Altreste).

        Unterordner (z. B. ``tmp``) und die Index-DB bleiben immer bestehen."""
        with self._lock:
            known = {os.path.basename(r["path"])
                     for r in self.db.execute("SELECT path FROM cache WHERE path != ''")}
            n = 0
            for name in os.listdir(self.cache_dir):
                full = os.path.join(self.cache_dir, name)
                if not os.path.isfile(full) or name == "cache.sqlite3" or name in known:
                    continue
                try:
                    os.remove(full)
                    n += 1
                except OSError:
                    pass
            if n:
                log.info("Cache-Bereinigung: %d verwaiste Datei(en) entfernt", n)
            return n

    def close(self) -> None:
        with self._lock:
            self.db.close()
