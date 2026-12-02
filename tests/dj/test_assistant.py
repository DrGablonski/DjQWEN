"""Tests fuer djqwen.dj.assistant – LLM-Tool-Pfad und deutscher Regel-Parser, offline."""

from __future__ import annotations

from typing import Any

from djqwen.dj.assistant import Assistant, AssistantSettings
from djqwen.dj.llm import LlmReply
from djqwen.model import SourceKind, Track, TrackRef


def _t(title: str, artist: str = "A") -> Track:
    return Track(ref=TrackRef(SourceKind.FILE, title), title=title, artist=artist)


class FakeCommands:
    def __init__(self):
        self.calls: list[tuple] = []
        self._now = {"title": "Aktiv", "artist": "Wer"}

    async def play(self, track, when="now"):
        self.calls.append(("play", str(track.ref), when))

    async def queue_clear(self):
        self.calls.append(("queue_clear",))
        return 3

    async def skip(self): self.calls.append(("skip",))
    async def previous(self): self.calls.append(("previous",))
    async def pause(self): self.calls.append(("pause",))
    async def resume(self): self.calls.append(("resume",))
    async def toggle(self): self.calls.append(("toggle",))
    async def set_volume(self, percent): self.calls.append(("volume", percent))
    async def volume_step(self, delta): self.calls.append(("volume_step", delta))
    async def set_dj_mode(self, on): self.calls.append(("dj_mode", on))
    async def now_playing(self): return self._now
    async def history(self, limit): return [_t("Alt", "Z")]
    async def set_sleep_timer(self, minutes): self.calls.append(("sleep", minutes))


def _search(hits):
    async def fn(query, limit):
        return list(hits)[:limit]
    return fn


# ---------------------------------------------------------------- LLM-Tool-Pfad
class ToolCallingLlm:
    """Ruft nachgebaut die angegebenen Tool-Handler auf, wie die echte Tool-Schleife."""

    def __init__(self, calls, *, content="Erledigt.", available=True):
        self.available = available
        if isinstance(calls, str):
            calls = [(calls, {})]
        self.calls = list(calls)
        self.content = content

    async def complete(self, messages, *, profile="", tools=None, run_tools=True):
        if tools is not None:
            for name, args in self.calls:
                if name in tools:
                    await tools[name].handler(args)
        return LlmReply(content=self.content)


async def test_llm_tool_loop_records_action():
    cmds = FakeCommands()
    a = Assistant(commands=cmds, llm=ToolCallingLlm("skip"))
    res = await a.ask("skip")
    assert res["actions"] == [{"action": "skip"}]
    assert ("skip",) in cmds.calls


async def test_llm_search_then_play_by_index():
    cmds = FakeCommands()
    a = Assistant(commands=cmds, search=_search([_t("Treffer", "Band")]),
                  llm=ToolCallingLlm([("search", {"query": "band"}),
                                      ("play", {"index": 0, "when": "now"})],
                                     content="Spielt."))
    res = await a.ask("such band und spiel sie")
    assert res["actions"][0]["action"] == "play"
    assert ("play", "file:Treffer", "now") in cmds.calls


async def test_llm_unavailable_uses_rules():
    a = Assistant(commands=FakeCommands(), llm=ToolCallingLlm("skip", available=False))
    res = await a.ask("pause")   # Regeln, weil LLM nicht verfuegbar
    assert res["actions"] == [{"action": "pause"}]


# ---------------------------------------------------------------- Regel-Parser
async def test_rule_empty():
    assert await Assistant().ask("  ") == {"reply": "", "actions": []}


async def test_rule_pause_resume_skip_prev():
    for phrase, action in [("Pause", "pause"), ("weiter", "resume"),
                           ("skip", "skip"), ("zurueck", "previous")]:
        cmds = FakeCommands()
        res = await Assistant(commands=cmds).ask(phrase)
        assert res["actions"] == [{"action": action}]


async def test_rule_volume_absolute_and_step():
    cmds = FakeCommands()
    res = await Assistant(commands=cmds).ask("Lautstaerke auf 40")
    assert res["actions"] == [{"action": "volume", "percent": 40.0}]
    assert ("volume", 40.0) in cmds.calls

    cmds3 = FakeCommands()
    res3 = await Assistant(commands=cmds3).ask("etwas lauter")
    assert res3["actions"] == [{"action": "volume_step", "delta": 10.0}]
    assert ("volume_step", 10.0) in cmds3.calls


async def test_rule_dj_mode_on_off():
    cmds = FakeCommands()
    res = await Assistant(commands=cmds).ask("leg auf")
    assert res["actions"] == [{"action": "dj_mode", "on": True}]
    res2 = await Assistant(commands=FakeCommands()).ask("dj-modus aus")
    assert res2["actions"] == [{"action": "dj_mode", "on": False}]


async def test_rule_queue_clear():
    cmds = FakeCommands()
    res = await Assistant(commands=cmds).ask("Warteschlange leeren")
    assert res["actions"] == [{"action": "queue_clear", "removed": 3}]


async def test_rule_now_playing():
    res = await Assistant(commands=FakeCommands()).ask("was laeuft gerade?")
    assert "Aktiv" in res["reply"]


async def test_rule_history():
    res = await Assistant(commands=FakeCommands()).ask("verlauf")
    assert "Alt" in res["reply"]


async def test_rule_sleep_timer():
    cmds = FakeCommands()
    res = await Assistant(commands=cmds).ask("schlaf nach 30 min")
    assert res["actions"] == [{"action": "sleep_timer", "minutes": 30.0}]
    assert ("sleep", 30.0) in cmds.calls


async def test_rule_play_search():
    cmds = FakeCommands()
    a = Assistant(commands=cmds, search=_search([_t("Mein Lied", "Ich")]))
    res = await a.ask("spiel mein lied")
    assert res["actions"][0]["action"] == "play"
    assert ("play", "file:Mein Lied", "now") in cmds.calls


async def test_rule_unknown():
    res = await Assistant(commands=FakeCommands(), search=None).ask("qwertyuiop")
    assert "verstanden" in res["reply"]


def test_askresult_as_dict():
    from djqwen.dj.assistant import AskResult
    assert AskResult("hi", [{"action": "x"}]).as_dict() == {"reply": "hi", "actions": [{"action": "x"}]}
