"""EventBus: verteilt Kern-Ereignisse an WebSocket-Clients und interne Beobachter.

- ``publish`` laeuft im asyncio-Loop; aus fremden Threads ``publish_threadsafe``.
- Jeder Abonnent hat eine **begrenzte** Warteschlange. Haeufige Ereignisse (``position``,
  ``beat``) werden zusammengefasst (nur das neueste bleibt liegen); laeuft die Schlange trotzdem
  voll, fliegen zuerst alte ``position``/``beat``, dann die aeltesten sonstigen Ereignisse.
  Ein langsamer Client bremst so nie den Kern – er verpasst schlimmstenfalls Zwischenstaende
  (``state`` kommt bei jeder Aenderung ohnehin vollstaendig).
"""

from __future__ import annotations

import asyncio
import logging
from collections import deque
from typing import Callable

from djqwen.model import Event
from djqwen.redact import redact

log = logging.getLogger(__name__)

# Ereignisse, von denen nur das jeweils neueste interessiert.
COALESCE = frozenset({"position", "beat"})


class SubscriptionClosed(Exception):
    """Das Abo wurde beendet (Kern faehrt herunter oder Client weg)."""


class Subscription:
    """Begrenzte Ereignis-Schlange eines Abonnenten (z. B. ein WebSocket-Client)."""

    def __init__(self, bus: "EventBus", maxsize: int = 256) -> None:
        self._bus = bus
        self.maxsize = max(4, maxsize)
        self._items: deque[Event] = deque()
        self._waiter: asyncio.Event = asyncio.Event()
        self.dropped = 0
        self.closed = False

    # ------------------------------------------------------------ Einliefern (Loop)
    def put(self, ev: Event) -> None:
        if self.closed:
            return
        items = self._items
        if ev.type in COALESCE:
            for i in range(len(items) - 1, -1, -1):
                if items[i].type == ev.type:
                    del items[i]
                    self.dropped += 1
                    break
        items.append(ev)
        if len(items) > self.maxsize:
            self._shed()
        self._waiter.set()

    def _shed(self) -> None:
        items = self._items
        keep = [e for e in items if e.type not in COALESCE]
        if len(keep) + 2 <= self.maxsize:
            # nur die neuesten position/beat behalten
            newest = {}
            for e in items:
                if e.type in COALESCE:
                    newest[e.type] = e
            survivors = [e for e in items if e.type not in COALESCE or newest.get(e.type) is e]
        else:
            survivors = keep[-self.maxsize:]
        self.dropped += len(items) - len(survivors)
        self._items = deque(survivors)

    # ------------------------------------------------------------ Abholen
    async def get(self) -> Event:
        while not self._items:
            if self.closed:
                raise SubscriptionClosed()
            self._waiter.clear()
            await self._waiter.wait()
        return self._items.popleft()

    def get_nowait(self) -> Event | None:
        return self._items.popleft() if self._items else None

    def __len__(self) -> int:
        return len(self._items)

    def close(self) -> None:
        if not self.closed:
            self.closed = True
            self._bus._subs.discard(self)
            self._waiter.set()


class EventBus:
    def __init__(self) -> None:
        self._subs: set[Subscription] = set()
        self._listeners: list[Callable[[Event], None]] = []
        self._loop: asyncio.AbstractEventLoop | None = None

    def bind(self, loop: asyncio.AbstractEventLoop) -> None:
        self._loop = loop

    def subscribe(self, maxsize: int = 256) -> Subscription:
        sub = Subscription(self, maxsize)
        self._subs.add(sub)
        return sub

    def add_listener(self, fn: Callable[[Event], None]) -> None:
        """Synchroner Beobachter (im Loop aufgerufen, Fehler werden geloggt)."""
        self._listeners.append(fn)

    @property
    def subscriber_count(self) -> int:
        return len(self._subs)

    def publish(self, ev: Event) -> None:
        if ev.type in ("error", "download") and isinstance(ev.data.get("message"), str):
            # Fehlermeldungen enthalten gern URLs mit Schluesseln (PyAV/aiohttp)
            ev = Event(ev.type, {**ev.data, "message": redact(ev.data["message"])}, ev.ts)
        for fn in list(self._listeners):
            try:
                fn(ev)
            except Exception:  # noqa: BLE001
                log.exception("Event-Beobachter fehlgeschlagen (%s)", ev.type)
        for sub in list(self._subs):
            sub.put(ev)

    def publish_threadsafe(self, ev: Event) -> None:
        loop = self._loop
        if loop is None or loop.is_closed():
            return
        try:
            loop.call_soon_threadsafe(self.publish, ev)
        except RuntimeError:        # Loop beendet
            pass

    def close(self) -> None:
        for sub in list(self._subs):
            sub.close()
