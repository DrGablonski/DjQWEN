"""Warteschlange + Verlauf mit Shuffle/Repeat (reine Logik, keine Threads, kein asyncio).

- ``upcoming``: kommende Eintraege in Abspielreihenfolge (Shuffle waehlt beim ``peek`` zufaellig
  und merkt sich die Wahl, bis sie verbraucht/entfernt ist – so stimmen Vorladen und Abspielen ueberein).
- ``history``: gespielte Eintraege (neueste zuletzt), begrenzt.
- Repeat ONE: der aktuelle Eintrag folgt auf sich selbst (nur beim automatischen Weiterschalten).
- Repeat ALL: ist ``upcoming`` leer, werden die seit dem letzten Durchlauf gespielten Eintraege
  (als neue Eintraege mit neuen IDs) wieder angehaengt.
"""

from __future__ import annotations

import random
from typing import Iterable

from djqwen.model import QueueItem, RepeatMode, Track


class PlayQueue:
    def __init__(self, *, history_limit: int = 500, rng: random.Random | None = None) -> None:
        self.upcoming: list[QueueItem] = []
        self.history: list[QueueItem] = []
        self.history_limit = history_limit
        self.shuffle = False
        self.repeat = RepeatMode.OFF
        self._rng = rng or random.Random()
        self._pick: str | None = None          # gemerkte Shuffle-Wahl (Item-ID)
        self._cycle: list[QueueItem] = []      # fuer Repeat ALL: in diesem Durchlauf gespielt
        self._replayed: set[str] = set()       # schon in den naechsten Durchlauf uebernommen

    # ------------------------------------------------------------ Aendern
    def add(self, tracks: Iterable[Track], origin: str = "user", *,
            index: int | None = None) -> list[QueueItem]:
        items = [QueueItem(track=t, origin=origin) for t in tracks]
        if index is None:
            self.upcoming.extend(items)
        else:
            index = max(0, min(index, len(self.upcoming)))
            self.upcoming[index:index] = items
        return items

    def add_items(self, items: Iterable[QueueItem], *, index: int | None = None) -> None:
        items = list(items)
        if index is None:
            self.upcoming.extend(items)
        else:
            index = max(0, min(index, len(self.upcoming)))
            self.upcoming[index:index] = items

    def remove(self, item_id: str) -> QueueItem | None:
        for i, it in enumerate(self.upcoming):
            if it.id == item_id:
                del self.upcoming[i]
                if self._pick == item_id:
                    self._pick = None
                return it
        return None

    def move(self, item_id: str, index: int) -> bool:
        item = self.remove(item_id)
        if item is None:
            return False
        index = max(0, min(index, len(self.upcoming)))
        self.upcoming.insert(index, item)
        return True

    def clear(self) -> None:
        self.upcoming.clear()
        self._pick = None

    def get(self, item_id: str) -> QueueItem | None:
        return next((it for it in self.upcoming if it.id == item_id), None)

    def set_shuffle(self, on: bool) -> None:
        self.shuffle = bool(on)
        self._pick = None

    def set_repeat(self, mode: RepeatMode) -> None:
        self.repeat = RepeatMode(mode)
        if self.repeat != RepeatMode.ALL:
            self._cycle.clear()
            self._replayed.clear()

    # ------------------------------------------------------------ Auswahl
    def peek_next(self, current: QueueItem | None, *, auto: bool = True) -> QueueItem | None:
        """Wer kaeme als Naechstes? (ohne zu entnehmen). ``auto=False`` = Nutzer drueckt Weiter
        (Repeat ONE greift dann nicht)."""
        if auto and self.repeat == RepeatMode.ONE and current is not None:
            return current
        if not self.upcoming and self.repeat == RepeatMode.ALL:
            replay = list(self._cycle)
            if current is not None and all(it.id != current.id for it in replay):
                replay.append(current)
            self._cycle.clear()
            # der gerade laufende Eintrag ist schon im neuen Durchlauf – nicht erneut sammeln
            self._replayed = {it.id for it in replay}
            self.upcoming.extend(QueueItem(track=it.track, origin=it.origin) for it in replay)
        if not self.upcoming:
            return None
        if not self.shuffle:
            return self.upcoming[0]
        if self._pick is not None:
            hit = self.get(self._pick)
            if hit is not None:
                return hit
        choice = self._rng.choice(self.upcoming)
        self._pick = choice.id
        return choice

    def take(self, item: QueueItem) -> None:
        """``item`` beginnt zu spielen: aus ``upcoming`` entfernen (falls drin)."""
        self.remove(item.id)
        if self._pick == item.id:
            self._pick = None

    def push_history(self, item: QueueItem) -> None:
        if self.history and self.history[-1].id == item.id:
            return
        self.history.append(item)
        if len(self.history) > self.history_limit:
            del self.history[: len(self.history) - self.history_limit]
        if (self.repeat == RepeatMode.ALL and item.id not in self._replayed
                and all(it.id != item.id for it in self._cycle)):
            self._cycle.append(item)

    def pop_history(self) -> QueueItem | None:
        if not self.history:
            return None
        item = self.history.pop()
        if self._cycle and self._cycle[-1].id == item.id:
            self._cycle.pop()
        return item

    def history_tracks(self, limit: int = 50) -> list[Track]:
        return [it.track for it in self.history[-limit:]]

    # ------------------------------------------------------------ JSON
    def to_json(self) -> dict:
        return {"items": [it.to_json() for it in self.upcoming],
                "history_len": len(self.history)}

    def __len__(self) -> int:
        return len(self.upcoming)


