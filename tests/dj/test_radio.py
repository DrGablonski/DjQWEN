"""Tests fuer djqwen.dj.radio (NextTrackProvider) – deterministisches Scoring, offline."""

from __future__ import annotations

import json

from djqwen.dj.llm import LlmReply
from djqwen.dj.radio import RadioProvider, RadioSettings, _parse_json
from djqwen.model import SourceKind, Track, TrackRef

FILE = SourceKind.FILE


def _t(title: str, artist: str = "X", **extra) -> Track:
    return Track(ref=TrackRef(FILE, title), title=title, artist=artist, extra=extra)


class FakeHistory(list):
    """HistoryView: Liste von Tracks + optionale skip_rate pro ref."""

    def __init__(self, items=(), skips=None):
        super().__init__(items)
        self._skips = skips or {}

    def skip_rate(self, ref: str) -> float:
        return self._skips.get(ref, 0.0)


class FakeStats:
    def __init__(self, plays=None, top=None):
        self._plays = plays or {}
        self._top = top or []

    def artist_plays(self, artist: str) -> int:
        return self._plays.get(artist, 0)

    def top_artists(self, n: int):
        return self._top[:n]


def _similar(*tracks):
    async def fn(seed, limit):
        return list(tracks)[:limit]
    return fn


def _search(table):
    async def fn(text, limit):
        return list(table.get(text, []))[:limit]
    return fn


def _provider(**kw) -> RadioProvider:
    return RadioProvider(**kw)


# ---------------------------------------------------------------- Saat & Kandidaten
async def test_no_source_returns_empty():
    assert await _provider().next_tracks([_t("A")], None) == []


async def test_seed_from_history_when_no_current():
    seed_holder = {}

    async def sim(seed, limit):
        seed_holder["seed"] = seed
        return [_t("New")]
    out = await _provider(similar=sim).next_tracks([_t("Old")], None)
    assert seed_holder["seed"].title == "Old"
    assert [t.title for t in out] == ["New"]


# ---------------------------------------------------------------- Harte Sperre
async def test_recently_played_hard_blocked():
    cand = [_t("Repeat"), _t("Fresh")]
    hist = FakeHistory([_t("Repeat")])
    out = await _provider(similar=_similar(*cand), history=hist).next_tracks(hist, None, n=3)
    assert [t.title for t in out] == ["Fresh"]   # "Repeat" ist hart gesperrt


async def test_seed_itself_blocked():
    hist = FakeHistory([_t("Seed", "A")])
    out = await _provider(similar=_similar(_t("Seed", "A"), _t("Other", "B"))).next_tracks(
        hist, None, n=3)
    assert [t.title for t in out] == ["Other"]


# ---------------------------------------------------------------- Scoring
async def test_artist_penalty_lowers_rank():
    hist = FakeHistory([_t("Prev", "Kw")])
    cand = [_t("Same artist", "Kw"), _t("Other artist", "Zz")]
    out = await _provider(similar=_similar(*cand), history=hist).next_tracks(hist, None, n=2)
    assert out[0].artist == "Zz"   # Kuenstler-Abstand: anderer zuerst


async def test_skip_penalty_lowers_rank():
    hist = FakeHistory([_t("SeedTrk", "S")], skips={"file:Skipped": 1.0})
    cand = [_t("Skipped", "A"), _t("Loved", "B")]
    out = await _provider(similar=_similar(*cand), history=hist).next_tracks(hist, None, n=2)
    assert out[0].title == "Loved"


async def test_smooth_bpm_energy_ranked_higher():
    seed = _t("Seed", "S", bpm=120.0, energy=0.5)
    hist = FakeHistory([seed])
    near = _t("Near", "N", bpm=122.0, energy=0.52)
    far = _t("Far", "F", bpm=170.0, energy=0.95)
    out = await _provider(similar=_similar(far, near), history=hist).next_tracks(
        hist, seed, n=2)
    assert out[0].title == "Near"   # glatter Uebergang gewinnt


async def test_favorite_bonus_lifts_artist():
    seed = _t("Seed", "S")
    hist = FakeHistory([seed])
    stats = FakeStats(plays={"Beloved": 30})   # 30*0.1 -> capped 1.0 -> +favorite_bonus
    cand = [_t("Plain", "New"), _t("Hit", "Beloved")]
    s = RadioSettings(favorite_bonus=5.0)
    out = await _provider(similar=_similar(*cand), history=hist, stats=stats,
                          settings=s).next_tracks(hist, seed, n=2)
    assert out[0].artist == "Beloved"


async def test_similar_beats_search_weight():
    seed = _t("Seed", "S")
    hist = FakeHistory([seed])
    s = RadioSettings(similar_weight=1.0, search_weight=0.8)
    prov = RadioProvider(similar=_similar(_t("FromSimilar", "A")),
                         search=_search({"S Seed": [_t("FromSearch", "B")]}),
                         history=hist, settings=s)
    out = await prov.next_tracks(hist, seed, n=2)
    assert out[0].title == "FromSimilar"


async def test_search_only_when_no_similar():
    seed = _t("Seed", "S")
    hist = FakeHistory([seed])
    prov = RadioProvider(search=_search({"S Seed": [_t("Discovered", "B")]}), history=hist)
    out = await prov.next_tracks(hist, seed, n=1)
    assert [t.title for t in out] == ["Discovered"]


# ---------------------------------------------------------------- LLM-Auswahl
class FakeLlm:
    def __init__(self, content, *, available=True, ok=True):
        self.available = available
        self._content = content
        self.ok = ok

    async def say(self, prompt, *, profile=""):
        return LlmReply(content=self._content, ok=self.ok)


async def test_llm_pick_reorders():
    seed = _t("Seed", "S")
    hist = FakeHistory([seed])
    cand = [_t("One", "A"), _t("Two", "B"), _t("Three", "C")]
    llm = FakeLlm(json.dumps({"picks": [2, 0]}))
    prov = RadioProvider(similar=_similar(*cand), history=hist, llm=llm,
                         settings=RadioSettings(use_llm=True))
    out = await prov.next_tracks(hist, seed, n=2)
    assert [t.title for t in out] == ["Three", "One"]


async def test_llm_unavailable_uses_scoring():
    seed = _t("Seed", "S")
    hist = FakeHistory([seed])
    cand = [_t("High", "A"), _t("Low", "B")]
    prov = RadioProvider(similar=_similar(*cand), history=hist,
                         llm=FakeLlm(json.dumps({"picks": [1]}), available=False),
                         settings=RadioSettings(use_llm=True))
    out = await prov.next_tracks(hist, seed, n=2)
    assert out[0].title == "High"   # Scoring, LLM ignoriert


async def test_llm_bad_json_falls_back():
    seed = _t("Seed", "S")
    hist = FakeHistory([seed])
    cand = [_t("High", "A"), _t("Low", "B")]
    prov = RadioProvider(similar=_similar(*cand), history=hist,
                         llm=FakeLlm("kein json"), settings=RadioSettings(use_llm=True))
    out = await prov.next_tracks(hist, seed, n=1)
    assert out[0].title == "High"


def test_parse_json_extracts_block_from_prosa():
    assert _parse_json('Hier {"picks": [1, 2]} danke') == {"picks": [1, 2]}
    assert _parse_json("nichts") is None


async def test_likes_key_and_skips():
    class Stats(FakeStats):
        def liked_refs(self):
            return {"file:Liked", "file:Skipped"}

    seed = _t("Seed", "S", key="Am")
    history = FakeHistory(skips={"file:Skipped": 1.0})
    radio = RadioProvider(history=history, stats=Stats(), similar=_similar(
        _t("Skipped", key="Am"), _t("Other", key="G", bpm="nan"),
        _t("Same", musical_key="am"), _t("Liked")))
    assert [t.title for t in await radio.next_tracks([], seed, 4)] == [
        "Liked", "Same", "Other", "Skipped"]
