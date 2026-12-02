"""Template-Texte fuer den Notpfad (PLAN Prinzip 3, D2): wenn das LLM aus oder zu
langsam ist, moderiert der DJ mit zusammengesetzten Bausteinen weiter – nie still.

Portiert und verschlankt aus ``legacy/djqwen/moderation.py`` (kein Matrix-/Wunsch-
Bezug mehr, dafuer Kontext ueber die Audio-Stimmung aus ``analysis.beat``).
"""

from __future__ import annotations

import datetime as dt
import random
from collections import deque
from typing import Any
from zoneinfo import ZoneInfo

WAS = [
    "Das war {prev} von {prev_artist}.",
    "Das war {prev}. Ich hoffe, das hat dir gefallen!",
    "Okay, {prev} ist durch.",
    "{prev} – da hab ich richtig mitgewippt.",
    "Applaus fuer {prev_artist}!",
    "So, {prev} ist vorbei. Schade eigentlich.",
]
WAS_NO_ARTIST = [w for w in WAS if "{prev_artist}" not in w]

WAS_HOT = [
    "Puh, {prev}! Was fuer ein Brett.",
    "{prev}! Meine Pfoten qualmen noch.",
    "Was fuer eine Energie bei {prev}!",
]
WAS_FAST = [
    "{prev} mit {bpm} Beats pro Minute. Da musste ich schoen strampeln.",
    "{bpm} Beats pro Minute! {prev} war richtig schnell.",
]
WAS_DROPS = [
    "{prev}: {drops} Drops in einem Song. Ich hab mitgezaehlt.",
    "{prev} mit {drops} Drops. Mein Herz haelt das kaum aus.",
]
WAS_CALM = [
    "Schoen entspannt war das: {prev}.",
    "{prev}, zum Dahinschmelzen.",
]

SPRUCH = [
    "Ich hoffe, du hast was zu trinken. Ich hab meinen Kaffee.",
    "Hier ist dein {dj}, und es ist {tageszeit}.",
    "Lautstaerke passt? Sonst sag Bescheid.",
    "Bleib dran, es wird noch besser.",
    "Wer tanzt, gewinnt. Ich seh dich zwar nicht, aber ich glaub an dich.",
    "Kleiner Tipp vom Baeren: Wasser trinken nicht vergessen.",
    "Die Plattenteller sind heiss heute.",
    "Schoen, dass du da bist.",
]

AUTOPLAY = [
    "Ich hab da noch was Passendes fuer dich gefunden.",
    "Die Warteschlange ist leer, also such ich mir selbst was aus.",
    "Dein 24/7-Radio laeuft weiter. Gleich geht's los.",
]

JETZT = [
    "Und jetzt kommt {next} von {next_artist}!",
    "Weiter geht's mit {next} von {next_artist}.",
    "Als Naechstes: {next}. Lautstaerke hoch!",
    "Jetzt gibt's {next} auf die Ohren!",
    "Buehne frei fuer {next_artist} mit {next}!",
    "Und weiter mit {next}.",
]
JETZT_NO_ARTIST = [j for j in JETZT if "{next_artist}" not in j]

START = [
    "Hallo! Hier ist {dj}! Wir starten mit {next}.",
    "Guten {gruss}! {dj} am Pult. Los geht's mit {next}!",
    "Hey! Schoen, dass du da bist. Zum Anfang: {next}.",
]
DIREKT = [
    "Jetzt kommt: {next}!",
    "Okay, {next}. Auf geht's!",
    "Weiter mit {next}.",
    "Alles klar, {next} kommt sofort.",
]

# Zurufe mitten im Song (PLAN D6) – kurz, fuer Drop/Build/Break.
ZURUF = [
    "Haende hoch!", "Lauter!", "Geht ab hier!", "Ich liebe diesen Track!",
    "Wer tanzt mit?", "Was fuer eine Stimmung!", "Alle zusammen jetzt!",
]
DROP = [
    "Wooo! Was fuer ein Drop!", "Da ist der Drop!", "Baem! Genau so!",
    "Jetzt geht's richtig los!",
]
BUILD = [
    "Achtung, gleich kommt's!", "Spuerst du das? Da baut sich was auf!",
    "Macht euch bereit!", "Drei, zwei, eins ...",
]
BREAK = [
    "Kurz durchatmen.", "Geniess die Ruhe, gleich geht's weiter.",
    "Kleine Pause fuer die Pfoten.",
]
CALM = [
    "Ganz entspannt hier. Ich mag's.", "Schoen chillig gerade.",
    "Perfekt zum Zuruecklehnen.", "Baerenkuschel-Musik. Sehr gut.",
]
FAST = [
    "{bpm} Beats pro Minute! Meine Pfoten gluehen!", "Vollgas!",
    "Das Tempo hier, Wahnsinn!",
]

_ZAHLEN = ["null", "einen", "zwei", "drei", "vier", "fuenf", "sechs", "sieben",
           "acht", "neun", "zehn"]


class TemplateModerator:
    """Zufaellig zusammengesetzte Texte; dieselbe Formulierung nicht direkt zweimal."""

    def __init__(self, dj: str = "DJ Kwen", tz: str = "Europe/Berlin",
                 rng: random.Random | None = None) -> None:
        self.dj = dj
        self.rng = rng or random.Random()
        try:
            self.tz: Any = ZoneInfo(tz)
        except Exception:  # noqa: BLE001
            self.tz = None
        self.count = 0
        self._recent: deque[str] = deque(maxlen=12)

    # ---------------------------------------------------------------- Bausteine
    def _pick(self, pool: list[str]) -> str:
        fresh = [p for p in pool if p not in self._recent] or pool
        choice = self.rng.choice(fresh)
        self._recent.append(choice)
        return choice

    def _vars(self, prev: tuple[str, str], nxt: tuple[str, str], mood: dict) -> dict:
        now = dt.datetime.now(self.tz) if self.tz else dt.datetime.now()
        h = now.hour
        tageszeit = ("mitten in der Nacht" if h < 5 else "frueh am Morgen" if h < 10 else
                     "Mittag" if h < 14 else "Nachmittag" if h < 18 else
                     "Abend" if h < 23 else "spaet am Abend")
        gruss = "Morgen" if 5 <= h < 11 else "Tag" if 11 <= h < 18 else "Abend"
        return {"prev": prev[0], "prev_artist": prev[1], "next": nxt[0],
                "next_artist": nxt[1], "tageszeit": tageszeit, "gruss": gruss,
                "dj": self.dj, "nummer": self.count,
                "bpm": str(int(mood.get("bpm") or 0)),
                "drops": _ZAHLEN[min(int(mood.get("drops") or 0), len(_ZAHLEN) - 1)]}

    def _recap(self, mood: dict) -> list[str] | None:
        if not mood or mood.get("seconds", 0) < 20:
            return None
        energy, drops, bpm = mood.get("energy", 0.5), int(mood.get("drops") or 0), mood.get("bpm") or 0
        pools: list[list[str]] = []
        if drops >= 3:
            pools.append(WAS_DROPS)
        if bpm >= 128 and energy > 0.55:
            pools.append(WAS_FAST)
        if energy > 0.72:
            pools.append(WAS_HOT)
        if energy < 0.45:
            pools.append(WAS_CALM)
        return self.rng.choice(pools) if pools else None

    # ---------------------------------------------------------------- Uebergang
    def between(self, prev: tuple[str, str], nxt: tuple[str, str], *,
                mood: dict | None = None, dj_mode: bool = False,
                first: bool = False) -> str:
        """Text fuer die Pause zwischen zwei Titeln (LLM-Ausfall-Notpfad)."""
        self.count += 1
        mood = mood or {}
        v = self._vars(prev, nxt, mood)
        if first:
            return self._pick(START).format(**v)
        if not prev[0]:
            return self._pick(DIREKT).format(**v)
        recap = self._recap(mood)
        part_pool = recap if recap and self.rng.random() < 0.7 else (
            WAS if prev[1] else WAS_NO_ARTIST)
        parts = [self._pick(part_pool)]
        if dj_mode:
            parts.append(self._pick(AUTOPLAY))
        elif self.rng.random() < 0.4:
            parts.append(self._pick(SPRUCH))
        parts.append(self._pick(JETZT if nxt[1] else JETZT_NO_ARTIST))
        return " ".join(p.format(**v) for p in parts)

    def shout(self, current: tuple[str, str], *, mood: dict | None = None) -> str:
        """Kurzer Zuruf bei Drop/Build/Break (PLAN D6); `mood` = Beat-Zusammenfassung."""
        mood = mood or {}
        v = self._vars(("", ""), current, mood)
        section = mood.get("section", "groove")
        energy = mood.get("energy", 0.6)
        bpm = mood.get("bpm") or 0
        if section == "drop":
            pool = DROP
        elif section == "build":
            pool = BUILD
        elif section in ("break", "calm") or energy < 0.4:
            pool = BREAK if section == "break" else CALM
        elif bpm >= 126 and energy > 0.6:
            pool = FAST
        else:
            pool = ZURUF
        return self._pick(pool).format(**v)

    def reset(self) -> None:
        self.count = 0
        self._recent.clear()
