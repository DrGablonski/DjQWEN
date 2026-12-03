"""Match-Scoring fuer Suchtreffer (WP2, C1).

Einheitliches Wort-Matching fuer alle Quellen: Wie gut passt ein Titel
(Titel/Interpret/Album/Kanal) zu einer Suchanfrage? Der Resolver nutzt den
Score, um Jellyfin-Treffer an einer Schwelle abzuschneiden und YouTube-
Treffer zu sortieren. Portiert und erweitert aus ``legacy/djqwen/ytdl.py``.
"""

from __future__ import annotations

import re

_WORD_RE = re.compile(r"[^\W_]+", re.UNICODE)
# Fuellwoerter, die bei der Bewertung nichtzaehlen (englisch + deutsch).
IGNORED_WORDS = frozenset({
    "lyric", "lyrics", "video", "official", "audio", "the", "und", "and",
    "feat", "ft", "of", "der", "die", "das", "mit",
})

# Woerter, die eine bestimmte Fassung meinen. Steht eins in der Suche, muss
# es im Treffer stehen; steht keins in der Suche, wird das Original bevorzugt.
VERSION_WORDS = frozenset({
    "remix", "bootleg", "edit", "sped", "slowed", "nightcore", "mashup",
    "flip", "rework", "cover", "live", "acoustic", "instrumental", "reverb",
    "techno", "hardstyle", "phonk", "goth", "rmx", "vip", "remaster",
    "karaoke", "8d", "spedup",
})

# Kanal-Namen, die auf ein offizielles Musik-Upload schliessen lassen.
_OFFICIAL_CHANNEL_RE = re.compile(
    r"(?:\bvevo\b|-?\s*topic$|\bofficial\b|\b101\s*songs\b|\baudio\b\s*$)",
    re.IGNORECASE,
)


def words(text: str) -> set[str]:
    """Kleingeschriebene Woerter eines Textes, ohne Fuellwoerter, ab 2 Zeichen."""
    return {w for w in _WORD_RE.findall((text or "").lower())
            if len(w) >= 2 and w not in IGNORED_WORDS}


def match_score(query: str, *fields: str) -> float:
    """Anteil der Suchwoerter, die in den Feldern vorkommen (0..1)."""
    wanted = words(query)
    if not wanted:
        return 0.0
    have: set[str] = set()
    for f in fields:
        have |= words(f)
    return len(wanted & have) / len(wanted)


def version_penalty(query: str, title: str) -> float:
    """Strafe (<= 0) fuer falsche Fassungen: Remix gesucht aber Original
    gefunden (-0.5) oder umgekehrt (-0.3 pro Fremd-Fassung, max -0.6)."""
    wanted = words(query)
    if not wanted:
        return 0.0
    want_version = wanted & VERSION_WORDS
    has_version = words(title) & VERSION_WORDS
    if want_version and not (want_version & has_version):
        return -0.5
    if not want_version and has_version:
        return -0.3 * min(len(has_version), 2)
    return 0.0


def official_channel_bonus(channel: str) -> float:
    """Bonus fuer offizielle Musik-Kanaele (VEVO, „… - Topic“, „…official“)."""
    return 0.15 if _OFFICIAL_CHANNEL_RE.search(channel or "") else 0.0
