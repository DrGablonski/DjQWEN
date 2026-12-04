"""DJ-Modus / Autoplay (``NextTrackProvider``): die leere Queue fuellt sich selbst.

Ablauf: Saat (aktueller Titel, sonst letzter Verlauf) -> Kandidaten per injizierter
``similar``/``search`` -> **deterministisches Scoring** mit Verlauf:

* nicht kuerzlich gespielt (harte Sperre, sonst grosse Strafe),
* Kuenstler-Abstand (Interpreten, die gerade liefen, werden gedaempft),
* niedrige Skip-Rate erwuenscht,
* glatter Energie-/BPM-Verlauf (keinen Sprung zum aktuellen Charakter),
* leichte Belohnung fuer haeufig gehoerte Interpreten (DJ-Gedaechtnis).

Optional entscheidet ein LLM zwischen den Top-Kandidaten (Begruendung); ohne LLM
oder bei Fehler zaehlt reines Scoring. Alles injizierbar, keine Imports aus
``sources``/``library``/``playback`` – nur die schmalen Protokolle aus ``protocols``.
"""

from __future__ import annotations

import asyncio
import json
import logging
from dataclasses import dataclass
from typing import Any

from ..model import Track
from .llm import LlmClient
from .protocols import HistoryView, SearchFn, SimilarFn, StatsView, track_seed

log = logging.getLogger(__name__)


@dataclass(slots=True)
class RadioSettings:
    """Scoring-Gewichte und Grenzen; nur WP5 fuellt sie aus Config/Env."""

    candidate_limit: int = 30
    recent_avoid: int = 40              # letzte N Titel: harte Sperre
    artist_avoid: int = 15              # letzte N Titel: Kuenstler-Abstand
    similar_weight: float = 1.0         # Grundvertrauen in similar-Treffer
    search_weight: float = 0.8
    artist_penalty: float = 1.2         # pro Kuenstler-Treffer im Abstandsfenster
    skip_penalty: float = 2.0           # x Skip-Rate (0..1)
    bpm_penalty: float = 0.004          # pro BPM Abstand vom Saat-Tempo
    energy_penalty: float = 2.0         # pro Energie-Abstand (0..1)
    favorite_bonus: float = 0.2         # pro (gekappter)plays-Signal
    use_llm: bool = False
    llm_profile: str = ""
    llm_budget_s: float = 4.0
    top_for_llm: int = 6


def _extra_num(track: Track, key: str) -> float | None:
    val = track.extra.get(key) if isinstance(track.extra, dict) else None
    try:
        return float(val) if val is not None else None
    except (TypeError, ValueError):
        return None


def _artist_key(name: str) -> str:
    return (name or "").strip().lower()


class RadioProvider:
    """Liefert Nachschub fuer den DJ-Modus. Erfuellt ``djqwen.model.NextTrackProvider``."""

    def __init__(self, *, similar: SimilarFn | None = None, search: SearchFn | None = None,
                 history: HistoryView | None = None, stats: StatsView | None = None,
                 llm: LlmClient | None = None, settings: RadioSettings | None = None) -> None:
        self.similar = similar
        self.search = search
        self.history = history
        self.stats = stats
        self.llm = llm
        self.settings = settings or RadioSettings()

    # ---------------------------------------------------------------- Saat
    def _seed(self, history: list[Track], current: Track | None) -> Track | None:
        if current is not None:
            return current
        for t in history:
            if t.title or t.artist:
                return t
        return history[0] if history else None

    async def _candidates(self, seed: Track | None) -> list[tuple[Track, float]]:
        """Kandidaten + Grundgewicht (aehnlich > Suche), stabil in Einfuegereihenfolge."""
        out: dict[str, tuple[Track, float]] = {}
        limit = self.settings.candidate_limit

        async def _collect(fn, weight, *args) -> None:
            try:
                res = await fn(*args, limit)
            except Exception as exc:  # noqa: BLE001 – eine Quelle darf scheitern
                log.info("Radio-Kandidatenquelle fehlgeschlagen: %s", exc.__class__.__name__)
                res = []
            for t in res:
                key = str(t.ref)
                if key not in out:
                    out[key] = (t, weight)
                else:
                    t0, w0 = out[key]
                    out[key] = (t0, max(w0, weight))

        if seed is not None and self.similar is not None:
            await _collect(self.similar, self.settings.similar_weight, seed)
        if seed is not None and self.search is not None:
            seed_text = track_seed(seed)
            if seed_text:
                await _collect(self.search, self.settings.search_weight, seed_text)
        # Ohne Saat, aber mit Statistik: beliebte Interpreten als Saat nutzen.
        if not out and self.search is not None and self.stats is not None:
            try:
                for artist, _ in self.stats.top_artists(5):
                    if artist:
                        await _collect(self.search, self.settings.search_weight * 0.7, artist)
            except Exception:  # noqa: BLE001
                log.debug("Top-Interpreten fuer die Saat nicht verfuegbar", exc_info=True)
        return list(out.values())

    # ---------------------------------------------------------------- Scoring
    def _recent(self, history: list[Track],
                current: Track | None) -> tuple[set[str], dict[str, int], set[str]]:
        seq = ([current] if current is not None else []) + list(history)
        seen_ids: set[str] = set()
        recent_artists: dict[str, int] = {}
        for i, t in enumerate(seq):
            seen_ids.add(str(t.ref))
            ak = _artist_key(t.artist)
            if ak and i < self.settings.artist_avoid:
                recent_artists[ak] = recent_artists.get(ak, 0) + 1
        hard_ids = {str(t.ref) for t in seq[: self.settings.recent_avoid]}
        return hard_ids, recent_artists, seen_ids

    def _score(self, cand: Track, weight: float, seed: Track | None,
               hard_ids: set[str], recent_artists: dict[str, int],
               seen_ids: set[str]) -> float:
        if str(cand.ref) in hard_ids:
            return float("-inf")
        if seed is not None and str(cand.ref) == str(seed.ref):
            return float("-inf")
        s = weight
        ak = _artist_key(cand.artist)
        if ak and ak in recent_artists:
            s -= self.settings.artist_penalty * recent_artists[ak]
        # Skip-Rate (aus Verlauf/Statistik), falls die HistoryView sie kennt.
        try:
            s -= self.settings.skip_penalty * float(self.history.skip_rate(str(cand.ref)))
        except Exception:  # noqa: BLE001 – Methode optional/unbekannt
            log.debug("Skip-Rate nicht verfuegbar", exc_info=True)
        # Glatter Verlauf: BPM-/Energie-Abstand zur Saat.
        if seed is not None:
            sb, cb = _extra_num(seed, "bpm"), _extra_num(cand, "bpm")
            if sb is not None and cb is not None:
                s -= self.settings.bpm_penalty * abs(sb - cb)
            se, ce = _extra_num(seed, "energy"), _extra_num(cand, "energy")
            if se is not None and ce is not None:
                s -= self.settings.energy_penalty * abs(se - ce)
        # DJ-Gedaechtnis: haeufig gehoerte Interpreten leicht bevorzugen (geklemmt).
        if self.stats is not None and ak:
            try:
                s += min(1.0, float(self.stats.artist_plays(cand.artist)) * 0.1) * \
                    self.settings.favorite_bonus * 5
            except Exception:  # noqa: BLE001
                log.debug("Interpreten-Statistik nicht verfuegbar", exc_info=True)
        return s

    # ---------------------------------------------------------------- Oeffentlich
    async def next_tracks(self, history: list[Track], current: Track | None,
                          n: int = 3) -> list[Track]:
        if n <= 0:
            return []
        seed = self._seed(history, current)
        cands = await self._candidates(seed)
        if not cands:
            return []
        hard_ids, recent_artists, seen_ids = self._recent(history, current)
        scored = [(self._score(t, w, seed, hard_ids, recent_artists, seen_ids), i, t)
                  for i, (t, w) in enumerate(cands)]
        scored = [row for row in scored if row[0] != float("-inf")]
        # Deterministisch: Score absteigend, dann urspruengliche Reihenfolge.
        scored.sort(key=lambda r: (-r[0], r[1]))
        ranked = [t for _, _, t in scored]
        if not ranked:
            return []
        if self.settings.use_llm and self.llm is not None and getattr(self.llm, "available", False):
            picked = await self._llm_pick(ranked[: self.settings.top_for_llm], seed, n)
            if picked:
                return picked
        return ranked[:n]

    async def _llm_pick(self, ranked: list[Track], seed: Track | None, n: int) -> list[Track] | None:
        """LLM waehlt aus den Top-Kandidaten; Fehler/Timeout -> None (= Scoring nutzen)."""
        menu = [{"i": i, "title": t.title, "artist": t.artist} for i, t in enumerate(ranked)]
        prompt = (
            "Waehle aus der Liste (Feld i) die besten "
            f"{n} Titel fuer einen fluessigen Radio-Uebergang. Antworte NUR mit JSON "
            '{"picks": [i, ...]}.\n'
            f"Laeuft gerade: {seed.title if seed else 'nichts'}\n"
            "Kandidaten: " + json.dumps(menu, ensure_ascii=False))
        try:
            reply = await asyncio.wait_for(
                self.llm.say(prompt, profile=self.settings.llm_profile),
                timeout=self.settings.llm_budget_s)
            if not reply.ok or not reply.content:
                return None
            data = _parse_json(reply.content)
            picks = data.get("picks") if isinstance(data, dict) else None
            if not isinstance(picks, list):
                return None
            chosen: list[Track] = []
            used: set[int] = set()
            for idx in picks:
                try:
                    i = int(idx)
                except (TypeError, ValueError):
                    continue
                if 0 <= i < len(ranked) and i not in used:
                    used.add(i)
                    chosen.append(ranked[i])
                if len(chosen) >= n:
                    break
            if not chosen:
                return None
            # Nicht gewaehlete Top-Kandidaten auffuellen, damit n voll wird.
            for t in ranked:
                if len(chosen) >= n:
                    break
                if t.ref not in [c.ref for c in chosen]:
                    chosen.append(t)
            return chosen
        except (asyncio.TimeoutError, Exception) as exc:  # noqa: BLE001
            log.info("Radio-LLM-Auswahl uebersprungen (%s)", exc.__class__.__name__)
            return None


def _parse_json(text: str) -> Any:
    """Modell-Antwort enthaelt oft Prosa ums JSON – ersten {...}-Block extrahieren."""
    text = text.strip()
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        pass
    start, end = text.find("{"), text.rfind("}")
    if start != -1 and end > start:
        try:
            return json.loads(text[start: end + 1])
        except json.JSONDecodeError:
            return None
    return None
