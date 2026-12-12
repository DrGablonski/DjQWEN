"""Tests fuer djqwen.dj.moderator (Narrator) – offline, ohne echtes TTS/LLM."""

from __future__ import annotations

import asyncio
import random
from typing import Any

import numpy as np

from djqwen.dj.llm import LlmReply
from djqwen.dj.moderator import Moderator, ModeratorSettings, _clip
from djqwen.dj.templates import TemplateModerator
from djqwen.model import SourceKind, Track, TrackRef, VoiceClip


def _track(title: str, artist: str = "Artist") -> Track:
    return Track(ref=TrackRef(SourceKind.FILE, title), title=title, artist=artist,
                 duration=200.0)


class FakeTts:
    def __init__(self, available: bool = True) -> None:
        self.available = available
        self.calls: list[tuple[str, str]] = []

    def synth(self, text: str, kind: str) -> VoiceClip:
        self.calls.append((text, kind))
        n = max(1, min(len(text), 50)) * 480
        pcm = np.zeros((n, 2), dtype=np.float32)
        return VoiceClip(pcm=pcm, text=text, kind=kind)


class FakeLlm:
    def __init__(self, content: str = "Modi-Text", *, available: bool = True,
                 delay: float = 0.0, ok: bool = True) -> None:
        self.available = available
        self.content = content
        self.delay = delay
        self.ok = ok
        self.prompts: list[str] = []

    async def say(self, prompt: str, *, profile: str = "") -> LlmReply:
        self.prompts.append(prompt)
        if self.delay:
            await asyncio.sleep(self.delay)
        return LlmReply(content=self.content, ok=self.ok, profile=profile)


_UNSET = object()


def _mod(tts=_UNSET, llm=None, *, rng=None, **s) -> Moderator:
    if tts is _UNSET:
        tts = FakeTts()
    return Moderator(llm=llm, tts=tts,
                     templates=TemplateModerator(rng=rng or random.Random(7)),
                     settings=ModeratorSettings(**s))


# ---------------------------------------------------------------- Haeufigkeit
async def test_no_voice_returns_none():
    assert await _mod(tts=None).transition(None, _track("N"), {}) is None
    assert await _mod(tts=FakeTts(available=False)).transition(None, _track("N"), {}) is None


async def test_every_n_transitions_gate():
    tts = FakeTts()
    mod = _mod(tts=tts, every_n_transitions=2)
    spoken = 0
    for i in range(5):
        clip = await mod.transition(_track(f"P{i}"), _track(f"N{i}"), {})
        spoken += clip is not None
    assert spoken == 3   # 1., 3., 5. Uebergang
    assert tts.calls[0][1] == "intro"   # erster = Intro


# ---------------------------------------------------------------- LLM / Notpfad
async def test_llm_success_uses_content():
    tts = FakeTts()
    await _mod(tts=tts, llm=FakeLlm("Hallo zusammen")).transition(None, _track("N"), {})
    assert tts.calls and tts.calls[0][0] == "Hallo zusammen"


async def test_llm_budget_timeout_falls_back_to_template():
    tts = FakeTts()
    mod = _mod(tts=tts, llm=FakeLlm("Zu spaeter Text", delay=5.0),
               llm_budget_s=0.05, every_n_transitions=1)
    clip = await mod.transition(_track("P"), _track("N"), {})
    assert clip is not None
    assert clip.text != "Zu spaeter Text"   # Template statt LLM
    assert clip.text                       # nie leer


async def test_llm_unavailable_uses_template():
    tts = FakeTts()
    await _mod(tts=tts, llm=FakeLlm(available=False)).transition(None, _track("N"), {})
    assert tts.calls and tts.calls[0][0] != ""


# ---------------------------------------------------------------- Wiederholung / Laenge
async def test_avoid_repeat_replaces_duplicate():
    tts = FakeTts()
    mod = _mod(tts=tts, llm=FakeLlm("Immer derselbe Satz"), every_n_transitions=1)
    first = await mod.transition(_track("A"), _track("B"), {})
    second = await mod.transition(_track("C"), _track("D"), {})
    assert first is not None and second is not None
    assert first.text == "Immer derselbe Satz"
    assert second.text != "Immer derselbe Satz"


def test_clip_hard_limit_at_boundary():
    text = "Erster Satz. " * 50
    out = _clip(text, 40)
    assert len(out) <= 40 + 4
    assert not out.endswith("Ers")   # nicht mitten im Wort abgeschnitten


def test_clip_keeps_short_text():
    assert _clip("Kurzer Text", 240) == "Kurzer Text"


# ---------------------------------------------------------------- Zuruf
async def test_shout_min_interval():
    tts = FakeTts()
    mod = _mod(tts=tts, shout_min_interval_s=1000.0, shout_probability=1.0)
    first = await mod.shout(_track("S"), {"mood": {"energy": 0.9}})
    second = await mod.shout(_track("S"), {"mood": {"energy": 0.9}})
    assert first is not None
    assert second is None   # zu knapp aufeinander


async def test_shout_probability_gate():
    tts = FakeTts()
    rng = random.Random(3)
    mod = _mod(tts=tts, shout_min_interval_s=0.0, shout_probability=0.0)
    mod.templates.rng = rng
    assert await mod.shout(_track("S"), {}) is None   # rng.random() > 0.0 -> uebersprungen


async def test_shout_without_voice_none():
    assert await _mod(tts=None).shout(_track("S"), {}) is None


# ---------------------------------------------------------------- Prompt-Inhalt
async def test_prompt_carries_context():
    llm = FakeLlm()
    mod = _mod(llm=llm, every_n_transitions=1)
    ctx: dict[str, Any] = {"hour": 22, "dj_mode": True,
                           "mood": {"bpm": 128, "energy": 0.8, "drops": 2}}
    await mod.transition(_track("Prev", "PA"), _track("Next", "NA"), ctx)
    p = llm.prompts[0]
    assert "Prev" in p and "Next" in p
    assert "22 Uhr" in p
    assert "DJ-Modus" in p
    assert "128" in p


async def test_styles_apply_to_template_and_llm():
    quiet = _mod(style="ruhig", shout_probability=1.0)
    assert "Lehn dich" in (await quiet.transition(None, _track("N"), {})).text
    assert await quiet.shout(_track("N"), {}) is None
    short = _mod(style="kurz")
    assert (await short.transition(None, _track("N"), {})).text == "N von Artist."
    llm = FakeLlm()
    await _mod(style="energisch", llm=llm).transition(None, _track("N"), {})
    assert "energisch" in llm.prompts[0]
