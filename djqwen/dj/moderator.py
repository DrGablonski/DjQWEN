"""``Narrator``-Implementierung: der DJ spricht, aber nie zu viel und nie stummlos.

Ein ``transition``-Aufruf entsteht VOR einem Titeluebergang (WP1 ruft rechtzeitig).
Reihenfolge:

1. **Haeufigkeit** – nicht vor jedem Titel (``ModeratorSettings.every_n_transitions``).
2. **Text**: das LLM schreibt eine kurze, abwechslungsreiche Moderation aus Kontext
   (vorheriger/naechster Titel, Uhrzeit, Stimmung/BPM/Energie, Verlauf, "lange nicht
   gehoert"). Dafuer gibt es ein hartes **Zeitbudget**; liefert das LLM nicht
   rechtzeitig oder fehlerhaft, greift der **Template-Notpfad**.
3. **Laenge**: harte Zeichen-Grenze (an Satz-/Wortgrenze abgeschnitten).
4. **Wiederholung**: frisch generierte Saetze werden gemerkt und nicht direkt doppelt
   verwendet.
5. **TTS**: ``PiperTts`` vertont den Text im Thread -> ``VoiceClip``. Ohne Stimme
   gibt es ``None`` (kein Ton, aber auch kein Absturz).

``shout`` liefert seltene Zurufe bei Drops (Mindestabstand, Wahrscheinlichkeit).
"""

from __future__ import annotations

import asyncio
import logging
import time
from collections import deque
from dataclasses import dataclass
from typing import Any

from ..model import Track, VoiceClip
from .llm import LlmClient
from .templates import TemplateModerator
from .tts import PiperTts

log = logging.getLogger(__name__)


@dataclass(slots=True)
class ModeratorSettings:
    """Steuerung der Moderation; nur WP5 fuellt sie aus Config/Env."""

    every_n_transitions: int = 1        # 1 = vor jedem Titel, 2 = jeder zweite, ...
    max_chars: int = 240                # harte Laengengrenze fuer den Sprechtext
    llm_budget_s: float = 3.5           # Zeit, bevor der Template-Notpfad greift
    shout_min_interval_s: float = 45.0  # fruehestens alle X Sekunden ein Zuruf
    shout_probability: float = 0.25     # Zuruf nur selten (Drop muss trotzdem laufen)
    profile: str = ""                   # LLM-Profil/Persona (leer = Standard)
    timezone: str = "Europe/Berlin"
    dj_name: str = "DJ Kwen"
    style: str = "normal"               # normal, ruhig, energisch oder kurz
    max_recent: int = 24                # Merkt sich letzte Texte/Redewendungen


def _clip(text: str, max_chars: int) -> str:
    """Auf harte Laenge kuerzen, moeglichst an Satz-/Wortgrenze (kein mitten-im-Wort)."""
    text = " ".join((text or "").split())
    if len(text) <= max_chars:
        return text
    cut = text[:max_chars]
    for sep in (".!?", ", ", " "):
        idx = cut.rfind(sep)
        if idx >= max(8, max_chars // 2):
            return cut[: idx + (1 if sep in ".!?" else 0)].rstrip()
    return cut.rstrip() + " ..."


def _mood_of(context: dict[str, Any]) -> dict[str, Any]:
    """Stimmungs-/Beat-Zusammenfassung aus dem Kontext (Lenient, diverse Schluessel)."""
    for key in ("mood", "beat", "prev_mood", "song"):
        val = context.get(key)
        if isinstance(val, dict) and val:
            return val
    return {}


def _track_tuple(track: Track | None) -> tuple[str, str]:
    if track is None:
        return ("", "")
    return (track.title or "", track.artist or "")


class Moderator:
    """Der DJ-Mund. Erfuellt das ``djqwen.model.Narrator``-Protokoll (strukturtreu)."""

    def __init__(self, llm: LlmClient | None = None, tts: PiperTts | None = None,
                 templates: TemplateModerator | None = None,
                 settings: ModeratorSettings | None = None) -> None:
        self.llm = llm
        self.tts = tts
        self.settings = settings or ModeratorSettings()
        self.templates = templates or TemplateModerator(
            dj=self.settings.dj_name, tz=self.settings.timezone)
        self._transition_count = 0
        self._last_shout_at = float("-inf")   # erster Zuruf nie gesperrt (monotonic kann klein sein)
        self._recent: deque[str] = deque(maxlen=self.settings.max_recent)

    @property
    def voice_available(self) -> bool:
        return self.tts is not None and getattr(self.tts, "available", False)

    # ---------------------------------------------------------------- Uebergang
    async def transition(self, prev: Track | None, nxt: Track,
                         context: dict[str, Any]) -> VoiceClip | None:
        if not self.voice_available:
            return None
        self._transition_count += 1
        if not self._speak_now():
            return None
        text = await self._text_for_transition(prev, nxt, context)
        text = _clip(self._avoid_repeat(text), self._limit())
        self._recent.append(text)
        return await self._speak(text, kind=self._kind_for(context))

    def _limit(self) -> int:
        limit = self.settings.max_chars
        return min(80, limit) if self.settings.style == "kurz" else limit

    def _speak_now(self) -> bool:
        every = max(1, self.settings.every_n_transitions)
        # Erster Uebergang oder alle `every` weiteren: sprechen.
        return (self._transition_count - 1) % every == 0

    def _kind_for(self, context: dict[str, Any]) -> str:
        if context.get("dj_mode"):
            return "transition"
        if self._transition_count <= 1:
            return "intro"
        return "transition"

    async def _text_for_transition(self, prev: Track | None, nxt: Track,
                                   context: dict[str, Any]) -> str:
        mood = _mood_of(context)
        song = nxt.title + (f" von {nxt.artist}" if nxt.artist else "")
        tmpl = {
            "kurz": f"{song}.",
            "ruhig": f"Lehn dich zurück und genieße {song}.",
            "energisch": f"Auf geht’s! Hier kommt {song}!",
        }.get(self.settings.style)
        if not tmpl:
            tmpl = self.templates.between(
                _track_tuple(prev), _track_tuple(nxt), mood=mood,
                dj_mode=bool(context.get("dj_mode")), first=bool(context.get("first")))
        if self.llm is None or not getattr(self.llm, "available", False):
            return tmpl
        prompt = self._build_prompt(prev, nxt, context, mood)
        try:
            reply = await asyncio.wait_for(
                self.llm.say(prompt, profile=self.settings.profile),
                timeout=self.settings.llm_budget_s)
        except asyncio.TimeoutError:
            log.info("LLM-Moderation ueber Budget (%.1fs) – Notpfad-Template",
                     self.settings.llm_budget_s)
            return tmpl
        except Exception as exc:  # noqa: BLE001
            log.warning("LLM-Moderation fehlgeschlagen (%s) – Notpfad", exc.__class__.__name__)
            return tmpl
        if not reply.ok or not reply.content:
            return tmpl
        return reply.content

    def _build_prompt(self, prev: Track | None, nxt: Track, context: dict[str, Any],
                      mood: dict[str, Any]) -> str:
        """Knapper deutschsprachiger Auftrag mit Kontext – kein Titel wird verraten."""
        style = {"ruhig": "ruhig und zurückhaltend", "kurz": "nur mit Titel und Interpret",
                 "energisch": "energisch und mitreißend"}.get(self.settings.style, "locker")
        lines = [
            "Du bist ein deutschsprachiger Radio-DJ. Sage in hoechstens "
            f"{self._limit()} Zeichen {style} den Uebergang an.",
            "Ein Satz, kein Englisch, keine Sonderzeichen, keine Emojis.",
        ]
        pt, pa = _track_tuple(prev)
        nt, na = _track_tuple(nxt)
        if pt:
            lines.append(f"Gerade gelaufen: {pt}" + (f" von {pa}" if pa else ""))
            if mood:
                lines.append(
                    f"Stimmung davon: BPM {int(mood.get('bpm') or 0)}, "
                    f"Energie {round(float(mood.get('energy') or 0), 2)}, "
                    f"Drops {int(mood.get('drops') or 0)}.")
        lines.append(f"Als Naechstes: {nt}" + (f" von {na}" if na else ""))
        if context.get("hour") is not None:
            lines.append(f"Uhrzeit: {int(context['hour'])} Uhr.")
        hist = context.get("history") or []
        if isinstance(hist, list) and hist:
            names = [t.title for t in hist[:5] if isinstance(t, Track) and t.title]
            if names:
                lines.append("Zuletzt gespielt: " + ", ".join(names))
        gap = context.get("next_days_since")
        if isinstance(gap, (int, float)) and gap >= 14:
            lines.append(f"Diesen Titel hast du seit {int(gap)} Tagen nicht gehoert.")
        if context.get("dj_mode"):
            lines.append("Die Warteschlange war leer, du hast selbst gewaehlt (DJ-Modus).")
        if self._recent:
            lines.append("Avoidere diese letzten Ansaetze: " +
                         "; ".join(list(self._recent)[-3:]))
        return "\n".join(lines)

    def _avoid_repeat(self, text: str) -> str:
        key = text.lower().strip()
        if key and key in (r.lower() for r in self._recent):
            # LLM hat sich wiederholt -> neutraler Template als frischer Ersatz.
            return self.templates.between(("", ""), ("", ""), first=False) or text
        return text

    # ---------------------------------------------------------------- Zuruf
    async def shout(self, current: Track, context: dict[str, Any]) -> VoiceClip | None:
        if not self.voice_available:
            return None
        if self.settings.style in ("ruhig", "kurz"):
            return None
        now = time.monotonic()
        if now - self._last_shout_at < self.settings.shout_min_interval_s:
            return None
        if self.templates.rng.random() > self.settings.shout_probability:
            return None
        mood = _mood_of(context)
        text = _clip(await self._shout_text(current, mood), self.settings.max_chars)
        self._last_shout_at = now
        self._recent.append(text)
        return await self._speak(text, kind="shout")

    async def _shout_text(self, current: Track, mood: dict[str, Any]) -> str:
        tmpl = self.templates.shout(_track_tuple(current), mood=mood)
        if self.llm is None or not getattr(self.llm, "available", False):
            return tmpl
        prompt = ("Du bist ein Radio-DJ. Rufe in max 80 Zeichen kurz und begeistert etwas "
                  "zum aktuellen Song. Deutsch, ein Ausrutscher, keine Sonderzeichen.\n"
                  f"Song: {current.title} von {current.artist}. "
                  f"Abschnitt: {mood.get('section', 'groove')}, "
                  f"Energie {round(float(mood.get('energy') or 0), 2)}.")
        try:
            reply = await asyncio.wait_for(
                self.llm.say(prompt, profile=self.settings.profile),
                timeout=self.settings.llm_budget_s)
        except (asyncio.TimeoutError, Exception):  # noqa: BLE001
            return tmpl
        return reply.content if (reply.ok and reply.content) else tmpl

    # ---------------------------------------------------------------- Sprechen
    async def _speak(self, text: str, kind: str) -> VoiceClip | None:
        if not text or not self.voice_available:
            return None
        try:
            clip = await asyncio.to_thread(self.tts.synth, text, kind)  # type: ignore[union-attr]
        except Exception:  # noqa: BLE001 – TTS im Thread darf nie hochkommen
            log.warning("TTS-Aufruf fehlgeschlagen", exc_info=True)
            return None
        return clip
