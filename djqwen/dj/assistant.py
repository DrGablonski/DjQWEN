"""„Frag DjQwen“ (PLAN D3): Freitext -> LLM mit Tools ->Player-Befehle + verbale Antwort.

Der Chat-Text geht an das LLM, dem Tools (function calls) angeboten werden:
``search``, ``play`` (now/next/end), ``queue_clear``, ``skip``, ``pause``, ``resume``,
``volume``, ``dj_mode``, ``now_playing``, ``history``, ``sleep_timer``. Jedes Tool fuehrt
einen Befehl ueber das injizierte ``PlayerCommands``-Protokoll aus und notiert eine
Aktion. Ergebnis: ``{"reply": str, "actions": [...]}`` (REWRITE §4 ``/dj/ask``).

Ohne LLM greift ein schlanker **Regel-Parser** fuer die haeufigsten deutschen Befehle,
damit die App auch ohne Cloud steuerbar bleibt (PLAN Prinzip 3).
"""

from __future__ import annotations

import logging
import re
from dataclasses import dataclass, field
from typing import Any

from ..model import Track
from .llm import LlmClient, ToolSpec
from .protocols import HistoryView, PlayerCommands, SearchFn

log = logging.getLogger(__name__)


@dataclass(slots=True)
class AssistantSettings:
    """Einstellungen fuer den Assistant; nur WP5 fuellt sie aus Config/Env."""

    profile: str = ""
    search_limit: int = 8
    volume_step: float = 10.0
    system: str = ("Du bist DjQwen, ein deutschsprachiger Musik-DJ-Assistent. "
                   "Nutze Tools, um Befehle auszufuehren, und antworte dann kurz auf Deutsch.")


@dataclass(slots=True)
class AskResult:
    reply: str
    actions: list[dict[str, Any]] = field(default_factory=list)

    def as_dict(self) -> dict[str, Any]:
        return {"reply": self.reply, "actions": self.actions}


class Assistant:
    """Chat-Steuerung. Erfuellt nicht das Narrator-Protokoll, ist aber Teil von WP3."""

    def __init__(self, *, commands: PlayerCommands | None = None,
                 search: SearchFn | None = None, history: HistoryView | None = None,
                 llm: LlmClient | None = None,
                 settings: AssistantSettings | None = None) -> None:
        self.commands = commands
        self.search = search
        self.history = history
        self.llm = llm
        self.settings = settings or AssistantSettings()
        self._results: list[Track] = []          # letzte Suchtreffer (fuer play per index)
        self._actions: list[dict[str, Any]] = []

    # ---------------------------------------------------------------- Oeffentlich
    async def ask(self, text: str) -> dict[str, Any]:
        """Eine Chat-Runde -> ``{"reply", "actions"}``. LLM, sonst Regel-Parser."""
        text = (text or "").strip()
        if not text:
            return {"reply": "", "actions": []}
        self._results = []
        self._actions = []
        if self.llm is not None and getattr(self.llm, "available", False):
            try:
                return await self._ask_llm(text)
            except Exception as exc:  # noqa: BLE001 – nie ohne Antwort scheitern
                log.warning("Assistant-LLM fehlgeschlagen (%s) – Regel-Parser",
                            exc.__class__.__name__)
        return await self._ask_rules(text)

    # ---------------------------------------------------------------- LLM-Pfad
    def _tools(self) -> dict[str, ToolSpec]:
        s = self.settings
        obj_str = {"type": "object"}
        return {
            "search": ToolSpec(
                "search", "Musik in den Quellen suchen; liefert nummerierte Treffer.",
                {"type": "object", "properties": {
                    "query": {"type": "string"},
                    "source": {"type": "string", "enum": ["all", "jellyfin", "youtube"]},
                    "limit": {"type": "integer"}},
                 "required": ["query"]},
                self._tool_search),
            "play": ToolSpec(
                "play", "Einen Titel abspielen: per index (letzter Suche) oder query.",
                {"type": "object", "properties": {
                    "index": {"type": "integer"}, "query": {"type": "string"},
                    "when": {"type": "string", "enum": ["now", "next", "end"]}},
                 "required": ["when"]},
                self._tool_play),
            "queue_clear": ToolSpec("queue_clear", "Warteschlange komplett leeren.",
                                    obj_str, self._tool_queue_clear),
            "skip": ToolSpec("skip", "Zum naechsten Titel springen.", obj_str, self._tool_skip),
            "pause": ToolSpec("pause", "Wiedergabe pausieren.", obj_str, self._tool_pause),
            "resume": ToolSpec("resume", "Wiedergabe fortsetzen.", obj_str, self._tool_resume),
            "volume": ToolSpec(
                "volume", "Lautstaerke setzen (0..300 Prozent).",
                {"type": "object", "properties": {"percent": {"type": "number"}},
                 "required": ["percent"]},
                self._tool_volume),
            "dj_mode": ToolSpec(
                "dj_mode", "DJ-Modus (24/7-Radio) ein-/ausschalten.",
                {"type": "object", "properties": {"on": {"type": "boolean"}},
                 "required": ["on"]},
                self._tool_dj_mode),
            "now_playing": ToolSpec("now_playing", "Aktuell gespielter Titel.",
                                    obj_str, self._tool_now_playing),
            "history": ToolSpec(
                "history", "Zuletzt gespielte Titel anzeigen.",
                {"type": "object", "properties": {"limit": {"type": "integer"}}},
                self._tool_history),
            "sleep_timer": ToolSpec(
                "sleep_timer", "Wiedergabe nach N Minuten stoppen (0 = aus).",
                {"type": "object", "properties": {"minutes": {"type": "number"}},
                 "required": ["minutes"]},
                self._tool_sleep),
        }

    async def _ask_llm(self, text: str) -> dict[str, Any]:
        messages = [{"role": "system", "content": self.settings.system},
                    {"role": "user", "content": text}]
        reply = await self.llm.complete(messages, profile=self.settings.profile,
                                        tools=self._tools(), run_tools=True)
        answer = reply.content or ("Erledigt." if self._actions else "Das hab ich nicht verstanden.")
        return {"reply": answer, "actions": self._actions}

    # ---------------------------------------------------------------- Tool-Handler
    def _act(self, name: str, **args: Any) -> None:
        self._actions.append({"action": name, **args})

    async def _tool_search(self, args: dict[str, Any]) -> Any:
        query = str(args.get("query", "")).strip()
        if not query or self.search is None:
            return {"results": []}
        limit = int(args.get("limit") or self.settings.search_limit)
        try:
            tracks = await self.search(query, limit)
        except Exception as exc:  # noqa: BLE001
            return {"error": exc.__class__.__name__, "results": []}
        self._results = tracks
        return {"results": [{"index": i, "title": t.title, "artist": t.artist,
                             "ref": str(t.ref)} for i, t in enumerate(tracks)]}

    async def _tool_play(self, args: dict[str, Any]) -> Any:
        when = str(args.get("when") or "now")
        if when not in ("now", "next", "end"):
            when = "now"
        track: Track | None = None
        idx = args.get("index")
        if isinstance(idx, int) and 0 <= idx < len(self._results):
            track = self._results[idx]
        else:
            query = str(args.get("query") or "").strip()
            if query and self.search is not None:
                try:
                    hits = await self.search(query, self.settings.search_limit)
                    track = hits[0] if hits else None
                except Exception:  # noqa: BLE001
                    track = None
        if track is None:
            return {"ok": False, "error": "kein Titel gefunden"}
        if self.commands is not None:
            await self.commands.play(track, when)
        self._act("play", ref=str(track.ref), title=track.title, when=when)
        return {"ok": True, "title": track.title, "artist": track.artist}

    async def _tool_queue_clear(self, args: dict[str, Any]) -> Any:
        n = 0
        if self.commands is not None:
            n = await self.commands.queue_clear()
        self._act("queue_clear", removed=n)
        return {"ok": True, "removed": n}

    async def _tool_skip(self, args: dict[str, Any]) -> Any:
        if self.commands is not None:
            await self.commands.skip()
        self._act("skip")
        return {"ok": True}

    async def _tool_pause(self, args: dict[str, Any]) -> Any:
        if self.commands is not None:
            await self.commands.pause()
        self._act("pause")
        return {"ok": True}

    async def _tool_resume(self, args: dict[str, Any]) -> Any:
        if self.commands is not None:
            await self.commands.resume()
        self._act("resume")
        return {"ok": True}

    async def _tool_volume(self, args: dict[str, Any]) -> Any:
        try:
            percent = max(0.0, min(300.0, float(args.get("percent", 100))))
        except (TypeError, ValueError):
            return {"ok": False, "error": "percent fehlt"}
        if self.commands is not None:
            await self.commands.set_volume(percent)
        self._act("volume", percent=percent)
        return {"ok": True, "percent": percent}

    async def _tool_dj_mode(self, args: dict[str, Any]) -> Any:
        on = bool(args.get("on", True))
        if self.commands is not None:
            await self.commands.set_dj_mode(on)
        self._act("dj_mode", on=on)
        return {"ok": True, "on": on}

    async def _tool_now_playing(self, args: dict[str, Any]) -> Any:
        info = await self.commands.now_playing() if self.commands is not None else None
        return {"now_playing": info}

    async def _tool_history(self, args: dict[str, Any]) -> Any:
        limit = int(args.get("limit") or 10)
        tracks: list[Track] = []
        if self.commands is not None:
            try:
                tracks = await self.commands.history(limit)
            except Exception:  # noqa: BLE001
                tracks = []
        elif self.history is not None:
            tracks = self.history.recent(limit)
        return {"history": [{"title": t.title, "artist": t.artist} for t in tracks]}

    async def _tool_sleep(self, args: dict[str, Any]) -> Any:
        try:
            minutes = max(0.0, float(args.get("minutes", 0)))
        except (TypeError, ValueError):
            return {"ok": False, "error": "minutes fehlt"}
        if self.commands is not None:
            await self.commands.set_sleep_timer(minutes)
        self._act("sleep_timer", minutes=minutes)
        return {"ok": True, "minutes": minutes}

    # ---------------------------------------------------------------- Regel-Notpfad
    async def _ask_rules(self, text: str) -> dict[str, Any]:
        t = text.lower().strip(" .!").strip()
        c = self.commands

        def num(pattern: str) -> float | None:
            m = re.search(pattern, t)
            return float(m.group(1)) if m else None

        # Lautstaerke
        if "lautst" in t or "volume" in t or "lauter" in t or "leiser" in t or "laut staerke" in t:
            val = num(r"(\d{1,3})")
            if val is not None and c is not None:
                await c.set_volume(min(300.0, val))
                self._act("volume", percent=val)
                return {"reply": f"Lautstaerke {int(val)} Prozent.", "actions": self._actions}
            if "leiser" in t and c is not None:
                await c.volume_step(-self.settings.volume_step)
                self._act("volume_step", delta=-self.settings.volume_step)
                return {"reply": "Etwas leiser.", "actions": self._actions}
            if "lauter" in t and c is not None:
                await c.volume_step(self.settings.volume_step)
                self._act("volume_step", delta=self.settings.volume_step)
                return {"reply": "Etwas lauter.", "actions": self._actions}

        # Wiedergabe-Grundbefehle
        if t in ("pause", "pausiere", "pausier", "halt", "stopp", "stop"):
            if c is not None:
                await c.pause()
            self._act("pause")
            return {"reply": "Pausiert.", "actions": self._actions}
        if t in ("weiter", "resume", "play", "playe", "spiele", "mach weiter", "go"):
            if c is not None:
                await c.resume()
            self._act("resume")
            return {"reply": "Lauft wieder.", "actions": self._actions}
        if t in ("skip", "nächster", "naechster", "next", "vor"):
            if c is not None:
                await c.skip()
            self._act("skip")
            return {"reply": "Zum naechsten Titel.", "actions": self._actions}
        if t in ("zurück", "zurueck", "vorheriger", "previous", "prev"):
            if c is not None:
                await c.previous()
            self._act("previous")
            return {"reply": "Zurueck zum letzten Titel.", "actions": self._actions}

        # DJ-Modus
        if any(k in t for k in ("dj-modus", "dj modus", "dj mode", "leg auf", "radio an",
                                "radio aus", "dj-modus an", "24/7")):
            off = any(k in t for k in ("aus", "off", "stop", "beende")) and "leg auf" not in t
            on = not off
            if c is not None:
                await c.set_dj_mode(on)
            self._act("dj_mode", on=on)
            return {"reply": "DJ-Modus an." if on else "DJ-Modus aus.", "actions": self._actions}

        # Warteschlange leeren
        if any(k in t for k in ("warteschlange", "queue", "schlange")) and \
                any(k in t for k in ("leer", "clear", "lösch", "loesch")):
            n = await c.queue_clear() if c is not None else 0
            self._act("queue_clear", removed=n)
            return {"reply": "Warteschlange ist leer.", "actions": self._actions}

        # Statusabfragen
        if any(k in t for k in ("was läuft", "was laeuft", "welcher song", "now playing",
                                "läuft gerade", "laeuft gerade", "was playing")):
            info = await c.now_playing() if c is not None else None
            if info and isinstance(info, dict):
                name = info.get("title") or "?"
                artist = info.get("artist") or ""
                return {"reply": f"Es laeuft: {name}" + (f" von {artist}" if artist else ""),
                        "actions": self._actions}
            return {"reply": "Gerade laeuft nichts.", "actions": self._actions}
        if "verlauf" in t or "zuletzt" in t or "history" in t:
            tracks = (await c.history(10)) if c is not None else (
                self.history.recent(10) if self.history is not None else [])
            names = ", ".join(f"{x.title} von {x.artist}" for x in tracks[:5])
            return {"reply": ("Zuletzt: " + names) if names else "Kein Verlauf.",
                    "actions": self._actions}

        # Sleep-Timer
        m = re.search(r"(?:(\d{1,3})\s*min|in\s*(\d{1,3})\s*min)", t)
        if m and any(k in t for k in ("schlaf", "sleep", "timer", "stop", "ende", "danach", "pause")):
            minutes = float(m.group(1) or m.group(2))
            if c is not None:
                await c.set_sleep_timer(minutes)
            self._act("sleep_timer", minutes=minutes)
            return {"reply": f"Stop nach {int(minutes)} Minuten.", "actions": self._actions}

        # "spiel <titel>" / Freitext-Suche
        m = re.search(r"(?:spiel|play|spiele)\s+(.+)$", t)
        query = (m.group(1) if m else t).strip()
        if query and self.search is not None and c is not None:
            try:
                hits = await self.search(query, self.settings.search_limit)
            except Exception:  # noqa: BLE001
                hits = []
            if hits:
                await c.play(hits[0], "now")
                self._act("play", ref=str(hits[0].ref), title=hits[0].title, when="now")
                return {"reply": f"Okay: {hits[0].title} von {hits[0].artist}.",
                        "actions": self._actions}
        return {"reply": "Das hab ich leider nicht verstanden.", "actions": self._actions}
