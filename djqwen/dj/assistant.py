"""„Frag DjQwen“: Freitext -> LLM mit Tools ->Player-Befehle + verbale Antwort.

Der Chat-Text geht an das LLM, dem Tools (function calls) angeboten werden:
``search``, ``play`` (now/next/end), ``queue_clear``, ``skip``, ``pause``, ``resume``,
``volume``, ``dj_mode``, ``now_playing``, ``history``, ``sleep_timer``. Jedes Tool fuehrt
einen Befehl ueber das injizierte ``PlayerCommands``-Protokoll aus und notiert eine
Aktion. Ergebnis: ``{"reply": str, "actions": [...]}``(``/dj/ask``).

Ohne LLM greift ein schlanker **Regel-Parser** fuer die haeufigsten deutschen Befehle,
damit die App auch ohne Cloud steuerbar bleibt.
"""

from __future__ import annotations

import asyncio
import logging
import re
from collections import deque
from dataclasses import dataclass, field
from typing import Any

from ..model import Track
from .llm import LlmClient, ToolSpec
from .protocols import HistoryView, PlayerCommands, SearchFn
from .radio import RadioProvider

log = logging.getLogger(__name__)


_PLAY = re.compile(r"^(?:bitte )?(?:spiele?|play) (?:mir )?(.+)$", re.I)
_PLAYLIST = re.compile(
    r"^(?:bitte )?(?:mache?|erstelle?|baue?|speichere?) (?:mir )?(?:eine )?"
    r"Playlist (?:namens |für (?:den |die |das )?|fuer (?:den |die |das )?|mit )?"
    r"(.+?)(?: mit (.+))?$", re.I)
_MORE = re.compile(
    r"(?:spiele? )?(?:mehr (?:wie (?:dieser song|dieses lied|dieser titel|das|der hier)|"
    r"davon|von diesem interpreten)|ähnliche (?:songs|titel))"
    r"(?:,? (?:aber )?(?:etwas )?(schneller|langsamer))?[.! ]*$", re.I)


def _mood_query(query: str) -> str:
    """Stimmungswuensche in Suchbegriffe fuer Musikquellen uebersetzen."""
    for pattern, term in (
        (r"entspann\w*|ruhig\w*|chill\w*|relax\w*", "Chillout"),
        (r"sommerabend|sonnenuntergang", "Summer Lounge"),
        (r"party|tanzen|tanzbar\w*", "Dance"),
        (r"konzentr\w*|fokus|lernen|arbeiten", "Lo-Fi"),
        (r"training|workout|energie\w*", "Workout"),
    ):
        if re.search(rf"\b(?:{pattern})\b", query, re.I):
            return term
    return query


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
                 llm: LlmClient | None = None, radio: RadioProvider | None = None,
                 settings: AssistantSettings | None = None) -> None:
        self.commands = commands
        self.search = search
        self.history = history
        self.llm = llm
        self.radio = radio or RadioProvider(search=search, history=history)
        self._lock = asyncio.Lock()
        self._dialog: deque[dict[str, str]] = deque(maxlen=8)
        self.settings = settings or AssistantSettings()
        self._selected: Track | None = None
        self._results: list[Track] = []          # letzte Suchtreffer (fuer play per index)
        self._actions: list[dict[str, Any]] = []

    # ---------------------------------------------------------------- Oeffentlich
    async def clear_context(self) -> None:
        """Dialog und Suchtreffer nach der laufenden Anfrage verwerfen."""
        async with self._lock:
            self._dialog.clear()
            self._selected = None
            self._results = []
            self._actions = []

    async def ask(self, text: str) -> dict[str, Any]:
        """Eine Chat-Runde -> ``{"reply", "actions"}``. LLM, sonst Regel-Parser."""
        text = (text or "").strip()
        if not text:
            return {"reply": "", "actions": []}
        # Geteilte Trefferliste und Aktionen jeweils genau einer Anfrage zuordnen.
        async with self._lock:
            self._actions = []
            result = await self._turn(text)
            self._dialog.append({"role": "user", "content": text[:500]})
            self._dialog.append({"role": "assistant", "content": result["reply"][:500]})
            return result

    async def _turn(self, text: str) -> dict[str, Any]:
        if re.search(r"\b(?:nicht|nichts|keine?)\b", text, re.I) and re.search(
                r"\b(?:spiele?|play|abspielen|weiter|fortsetzen|löschen|leeren)\b", text, re.I):
            return AskResult("Okay, ich ändere nichts.").as_dict()
        if _MORE.match(text) or _PLAYLIST.fullmatch(text.rstrip(" .!")):
            return await self._ask_rules(text)
        if self.llm is not None and getattr(self.llm, "available", False):
            try:
                return await self._ask_llm(text)
            except Exception as exc:  # noqa: BLE001 – nie ohne Antwort scheitern
                log.warning("Assistant-LLM fehlgeschlagen (%s) – Regel-Parser",
                            exc.__class__.__name__)
        if self._actions:
            return AskResult("Erledigt.", self._actions).as_dict()
        return await self._ask_rules(text)

    # ---------------------------------------------------------------- LLM-Pfad
    def _tools(self) -> dict[str, ToolSpec]:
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
            "create_playlist": ToolSpec(
                "create_playlist", "Lokale Playlist mit Suchtreffern speichern, ohne abzuspielen.",
                {"type": "object", "properties": {
                    "name": {"type": "string"}, "query": {"type": "string"}},
                 "required": ["name", "query"]},
                self._tool_playlist),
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
        tools = self._tools()
        # Keine Wiedergabe durch missverstandene Fragen oder reine Musiksuchen.
        intents = {
            "play": r"spiele?|play|abspielen|leg auf",
            "resume": r"weiter|resume|fortsetzen|play|spiele",
            "create_playlist": r"playlist",
            "dj_mode": r"dj|radio|leg auf|24/7",
            "queue_clear": r"leer\w*|clear|lösch\w*|loesch\w*",
            "skip": r"skip\w*|nächste\w*|naechste\w*|next|vor|überspring\w*",
            "pause": r"pause|pausier\w*|halt|stop\w*",
            "sleep_timer": r"schlaf\w*|sleep|timer|minuten?",
            "volume": r"laut\w*|leise\w*|volume",
        }
        question = re.match(r"^(?:was|wie|wer|wann|wo|warum|welch\w*|ist|läuft)\b", text, re.I)
        for tool, pattern in intents.items():
            if question or not re.search(rf"\b(?:{pattern})\b", text, re.I):
                tools.pop(tool)
        current = await self._current()
        status = "Gerade läuft " + str(current.get("title") or "nichts")
        if current.get("artist"):
            status += " von " + str(current["artist"])
        messages = [{"role": "system", "content": self.settings.system +
                     " Bei unklaren Wünschen nachfragen."}, *self._dialog,
                    {"role": "user", "content": status},
                    {"role": "user", "content": text}]
        reply = await self.llm.complete(messages, profile=self.settings.profile,
                                        tools=tools, run_tools=True)
        if not reply.ok and not self._actions:
            return await self._ask_rules(text)
        answer = reply.content or ("Erledigt." if self._actions else "Das hab ich nicht verstanden.")
        return {"reply": answer, "actions": self._actions}

    # ---------------------------------------------------------------- Tool-Handler
    def _act(self, action: str, **args: Any) -> None:
        self._actions.append({"action": action, **args})

    async def _current(self) -> dict[str, Any]:
        info = await self.commands.now_playing() if self.commands else None
        return (info.get("track") or info) if info else {}

    async def _tool_playlist(self, args: dict[str, Any]) -> dict[str, Any]:
        name = str(args.get("name") or "").strip()
        query = str(args.get("query") or "").strip()
        if not name or not query or self.commands is None:
            return {"error": "Name oder Suchbegriff fehlt."}
        await self._tool_search({"query": _mood_query(query)})
        tracks = list({t.ref: t for t in self._results}.values())
        if not tracks:
            return {"error": "Keine passenden Titel gefunden."}
        try:
            await self.commands.create_playlist(name, tracks)
        except Exception as exc:  # noqa: BLE001 – keine internen Details im Chat
            log.warning("Playlist nicht gespeichert (%s)", exc.__class__.__name__)
            return {"error": "Die Playlist konnte nicht gespeichert werden."}
        self._act("create_playlist", name=name, count=len(tracks))
        return {"ok": True, "name": name, "count": len(tracks)}

    async def _tool_search(self, args: dict[str, Any]) -> Any:
        self._results = []
        self._selected = None
        query = str(args.get("query", "")).strip()
        if not query or self.search is None:
            return {"results": []}
        limit = max(1, min(int(args.get("limit") or self.settings.search_limit), 30))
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
            return {"ok": False, "error": "Unbekannter Zeitpunkt"}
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
        if when == "now":
            self._selected = track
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
        info = await self._current()
        return {"now_playing": {key: info[key] for key in ("title", "artist", "album")
                               if key in info} or None}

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

        playlist = _PLAYLIST.fullmatch(text.rstrip(" .!"))
        if playlist:
            name = playlist[1].strip(' "„“')
            result = await self._tool_playlist({"name": name, "query": playlist[2] or name})
            answer = result.get("error") or f"Playlist „{name}“ mit {result['count']} Titeln gespeichert."
            return AskResult(answer, self._actions).as_dict()

        more = _MORE.fullmatch(t)
        if more and c is not None:
            current = await self._current()
            try:
                seed = Track.from_json(current)
            except (TypeError, ValueError):
                seed = None
            if seed:
                tempo = more[1]
                self._results = await self.radio.next_tracks(await c.history(40), seed, n=15 if tempo else 3)
                if tempo:
                    def bpm(track: Track) -> float:
                        try:
                            value = float(track.extra.get("bpm", 0))
                            return value if 0 < value < 400 else 0
                        except (TypeError, ValueError):
                            return 0

                    target = bpm(seed)
                    if not target:
                        return AskResult("Für diesen Titel fehlt das Tempo.").as_dict()
                    sign = 1 if tempo == "schneller" else -1
                    self._results = [track for track in self._results
                                     if bpm(track) and sign * (bpm(track) - target) > 0][:3]
            elif current.get("artist"):
                await self._tool_search({"query": current["artist"]})
                self._results = [x for x in self._results if x.title != current.get("title")][:3]
            elif self._selected:
                self._results = await self.radio.next_tracks([], self._selected, n=3)
            else:
                return AskResult("Welchen Song meinst du?").as_dict()
            if not self._results:
                return AskResult("Keine ähnlichen Titel gefunden.").as_dict()
            for index in range(len(self._results)):
                await self._tool_play({"index": index, "when": "end"})
            titles = ", ".join(x.title for x in self._results)
            return AskResult(f"In der Warteschlange: {titles}.", self._actions).as_dict()

        # Lautstaerke
        if re.match(r"^(?:bitte )?(?:mach(?:e)? )?(?:die )?(?:etwas )?"
                    r"(?:lautstärke|lautstaerke|laut staerke|volume|lauter|leiser)\b", t):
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
        if re.fullmatch(r"(?:bitte )?(?:leg auf|24/7|(?:dj[- ]mod(?:us|e)|radio) (?:an|aus|on|off))", t):
            off = any(k in t for k in ("aus", "off", "stop", "beende")) and "leg auf" not in t
            on = not off
            if c is not None:
                await c.set_dj_mode(on)
            self._act("dj_mode", on=on)
            return {"reply": "DJ-Modus an." if on else "DJ-Modus aus.", "actions": self._actions}

        # Warteschlange leeren
        if re.fullmatch(r"(?:bitte )?(?:(?:warteschlange|queue|schlange) (?:leeren|löschen|loeschen|clear)"
                        r"|(?:leere?|clear|lösche?|loesche?) (?:die )?(?:warteschlange|queue|schlange))", t):
            n = await c.queue_clear() if c is not None else 0
            self._act("queue_clear", removed=n)
            return {"reply": "Warteschlange ist leer.", "actions": self._actions}

        # Statusabfragen
        if any(k in t for k in ("was läuft", "was laeuft", "welcher song", "now playing",
                                "läuft gerade", "laeuft gerade", "was playing", "wer singt",
                                "von wem ist", "wer spielt")):
            info = await self._current()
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

        play = _PLAY.fullmatch(t)
        search = re.fullmatch(r"(?:suche?|finde|zeig mir|empfiehl mir) (.+)", t)
        if play or search:
            query = play[1] if play else search[1]
            choice = re.fullmatch(r"(?:(?:den|die|das|nummer) )?(ersten?|zweiten?|dritten?|\d{1,2})", query)
            if choice and play:
                value = choice[1]
                index = int(value) - 1 if value.isdigit() else ["erste", "zweite", "dritte"].index(value.rstrip("n"))
                if not 0 <= index < len(self._results):
                    return AskResult("Diesen Treffer gibt es nicht.").as_dict()
            else:
                await self._tool_search({"query": _mood_query(query)})
                index = 0
            if not self._results:
                return AskResult("Keine passenden Titel gefunden.").as_dict()
            if play and c is not None:
                await self._tool_play({"index": index, "when": "now"})
                track = self._results[index]
                return AskResult(f"Okay: {track.title} von {track.artist}.", self._actions).as_dict()
            titles = [f"{i}. {x.title} von {x.artist}" for i, x in enumerate(self._results, 1)]
            return AskResult("\n".join(titles)).as_dict()
        return AskResult("Das habe ich nicht verstanden. Was soll ich suchen oder spielen?").as_dict()
