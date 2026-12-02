"""Match-Scoring: Wortuebereinstimmung, Fassungs-Strafen, Kanal-Bonus."""

from __future__ import annotations

import pytest

from djqwen.sources.match import (match_score, official_channel_bonus,
                                  version_penalty, words)


def test_words_stops_und_kurzwoerter():
    got = words("The Official Audio und die Daft Punk")
    assert got == {"daft", "punk"}


def test_match_score_anteil_und_felder():
    assert match_score("daft punk get lucky", "Get Lucky") == pytest.approx(0.5)
    assert match_score("daft punk get lucky", "Get Lucky",
                       "Daft Punk", "Discovery") == pytest.approx(1.0)
    assert match_score("get lucky", "Never Gonna") == 0.0
    assert match_score("", "Egal") == 0.0
    assert match_score("the of und", "the of und") == 0.0  # nur Fuellwoerter


def test_version_penalty_falsche_fassung():
    assert version_penalty("bohemian rhapsody remix",
                           "Bohemian Rhapsody") == pytest.approx(-0.5)
    assert version_penalty("bohemian rhapsody", "Bohemian Rhapsody Live") \
        == pytest.approx(-0.3)
    assert version_penalty("bohemian rhapsody", "Bohemian Rhapsody Live Remix") \
        == pytest.approx(-0.6)  # gedeckelt
    assert version_penalty("bohemian rhapsody remix",
                           "Bohemian Rhapsody (Remix)") == 0.0
    assert version_penalty("bohemian rhapsody", "Bohemian Rhapsody") == 0.0


@pytest.mark.parametrize("channel,erwartet", [
    ("QueenVEVO", 0.0),  # kein Wortanfang vor "vevo"
    ("Queen - Topic", 0.15),
    ("officialqueen", 0.0),   # \bofficial\b: kein Wortbeginn vor "queen"?
    ("Queen Official", 0.15),
    ("101 Songs", 0.15),
    ("Some Channel", 0.0),
    ("", 0.0),
])
def test_official_channel_bonus(channel, erwartet):
    assert official_channel_bonus(channel) == pytest.approx(erwartet)
