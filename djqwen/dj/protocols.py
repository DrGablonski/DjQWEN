"""Kleine Protokolle: das, was WP3 aus Quellen/Bibliothek/Wiedergabe braucht.

WP3 darf per Besitzregel nicht aus ``sources/``, ``library/`` oder ``playback/``
importieren. Alles, was das DJ-Gehirn von dort benoetigt, wird hier als schmales
``typing.Protocol`` beschrieben, das WP5 spaeter mit den echten Implementierungen
verdrahtet (Dependency Injection). Nur ``djqwen.model`` wird importiert.
"""

from __future__ import annotations

import re
from typing import Any, Awaitable, Callable, Protocol, runtime_checkable

from ..model import Track

# --------------------------------------------------------------------------- Funktionen
# Quellen-Suche/Aehnlichkeit: asynchrone Funktionen, liefern Trefferliste.
SearchFn = Callable[[str, int], Awaitable[list[Track]]]
SimilarFn = Callable[[Track, int], Awaitable[list[Track]]]


# --------------------------------------------------------------------------- Bibliothek
@runtime_checkable
class HistoryView(Protocol):
    """Liesetzugriff auf den Spielverlauf (library/history.py)."""

    def recent(self, limit: int = 50) -> list[Track]:
        """Zuletzt gespielte Titel, neuster zuerst."""
        ...

    def last_played(self, ref_id: str) -> float | None:
        """Wann wurde dieser Titel zuletzt gespielt (epoch s) – None = nie."""
        ...

    def skip_rate(self, ref_id: str) -> float:
        """Anteil der Waehle, die mit Skip endeten (0..1); 0 = unbekannt/keine Daten."""
        ...


@runtime_checkable
class StatsView(Protocol):
    """Aggregierte Hoerstatistik fuer DJ-Gedaechtnis und Moderation."""

    def liked_refs(self) -> set[str]: ...

    def artist_plays(self, artist: str) -> int:
        """Wie oft dieser Interpret schon lief."""
        ...

    def top_artists(self, limit: int = 10) -> list[tuple[str, int]]:
        """Haengig gehoerte Interpreten (Name, Anzahl), meistgehoert zuerst."""
        ...


# --------------------------------------------------------------------------- Wiedergabe
@runtime_checkable
class PlayerCommands(Protocol):
    """Befehle, die der Assistant (D3) ausfuehrt. WP5 verdrahtet den PlayerController.

    Alle Methoden duerfen asynchron sein; der Assistant awaitet sie. Rueckgabewerte
    sind fuer die Chat-Antwort gedacht (z. B. now_playing/history)."""

    async def play(self, track: Track, when: str = "now") -> None:
        """Titel abspielen. ``when``: "now" | "next" | "end"."""
        ...

    async def create_playlist(self, name: str, tracks: list[Track]) -> None: ...

    async def queue_clear(self) -> int:
        """Warteschlange leeren, Anzahl entfernter Eintraege."""
        ...

    async def skip(self) -> None: ...
    async def previous(self) -> None: ...
    async def pause(self) -> None: ...
    async def resume(self) -> None: ...
    async def toggle(self) -> None: ...

    async def set_volume(self, percent: float) -> None:
        """0..300."""
        ...

    async def volume_step(self, delta: float) -> None:
        """Relativ in Prozentpunkten, z. B. +10 / -10."""
        ...

    async def set_dj_mode(self, on: bool) -> None: ...

    async def now_playing(self) -> dict[str, Any] | None:
        """Aktueller Titel + Position, oder None wenn nichts laeuft."""
        ...

    async def history(self, limit: int = 10) -> list[Track]: ...

    async def set_sleep_timer(self, minutes: float) -> None:
        """Wiedergabe nach ``minutes`` Minuten stoppen; 0 = Timer aus."""
        ...


def track_seed(track: Track) -> str:
    """Suchsaat aus einem Titel: Kuenstler + Titel (ohne Beiwerk in Klammern)."""
    title = re.sub(r"[\(\[][^\)\]]*[\)\]]", "", track.title or "").strip()
    parts = [p for p in (track.artist.strip(), title) if p]
    return " ".join(parts)
