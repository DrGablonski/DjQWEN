"""Ueberblendlaenge je Titelwechsel aus Tempo, Energie und Tonart.

Reine Funktion ohne Seiteneffekte: Ohne Analysedaten bleibt es bei der eingestellten
Laenge, 0 (lueckenlos) bleibt immer 0. Das Ergebnis bleibt zwischen 40 % und 150 % der
Einstellung, damit der Vorlauf der Engine (``prepare_seconds``) immer reicht.
"""

from __future__ import annotations

import math

from djqwen.model import Track


def _num(track: Track | None, key: str) -> float | None:
    extra = track.extra if track is not None and isinstance(track.extra, dict) else {}
    try:
        value = float(extra.get(key))
    except (TypeError, ValueError, OverflowError):
        return None
    return value if math.isfinite(value) and value >= 0 else None


def _key(track: Track | None) -> str:
    extra = track.extra if track is not None and isinstance(track.extra, dict) else {}
    value = extra.get("key") or extra.get("musical_key")
    return value.strip().casefold() if isinstance(value, str) else ""


def transition_seconds(base: float, current: Track | None, following: Track | None) -> float:
    """Laenge der Ueberblendung von ``current`` nach ``following`` in Sekunden."""
    if base <= 0:
        return 0.0
    factor = 1.0
    known = False
    b1, b2 = _num(current, "bpm"), _num(following, "bpm")
    if b1 and b2:
        known = True
        # Halbes/doppeltes Tempo passt ebenfalls zusammen.
        diff = min(abs(b1 - b2), abs(b1 - 2 * b2), abs(2 * b1 - b2))
        if diff <= 3:
            factor *= 1.25          # Tempo passt: laenger mischen
        elif diff > 20:
            factor *= 0.5           # Tempo bricht: kurz und klar wechseln
    e1, e2 = _num(current, "energy"), _num(following, "energy")
    if e1 is not None and e2 is not None:
        known = True
        mean = (e1 + e2) / 2
        if abs(e1 - e2) > 0.4:
            factor *= 0.7           # Energiesprung nicht verschmieren
        elif mean < 0.35:
            factor *= 1.25          # ruhige Titel weich ineinander
        elif mean > 0.75:
            factor *= 0.8
    k1, k2 = _key(current), _key(following)
    if k1 and k2:
        known = True
        factor *= 1.1 if k1 == k2 else 0.85
    if not known:
        return base
    return round(min(base * 1.5, max(base * 0.4, base * factor)), 3)
