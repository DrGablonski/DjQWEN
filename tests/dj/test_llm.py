"""LlmClient gegen einen echten aiohttp-Testserver (offline, kein Netz)."""

import asyncio
import socket

import aiohttp
import pytest
from aiohttp import web

from djqwen.dj.llm import LlmClient, LlmProfile, LlmSettings


def _free_port() -> int:
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


async def _serve(handler) -> tuple[web.AppRunner, str]:
    app = web.Application()
    app.router.add_post("/v1/chat/completions", handler)
    runner = web.AppRunner(app)
    await runner.setup()
    site = web.TCPSite(runner, "127.0.0.1", _free_port())
    await site.start()
    host, port = runner.addresses[0][:2]
    return runner, f"http://{host}:{port}/v1"


def _reply(content=None, tool_calls=None):
    msg = {"role": "assistant", "content": content}
    if tool_calls:
        msg["tool_calls"] = tool_calls
    return web.json_response(
        {"choices": [{"message": msg, "finish_reason": "stop"}]})


def _profile(base_url: str) -> LlmProfile:
    return LlmProfile(name="p", base_url=base_url, model="m", api_key="sekret-xyz",
                      persona="Du bist Test-DJ.")


async def test_complete_returns_content():
    async def handler(req):
        body = await req.json()
        assert body["model"] == "m"
        assert req.headers.get("Authorization") == "Bearer sekret-xyz"
        return _reply(content="Hallo!")
    runner, base = await _serve(handler)
    try:
        async with aiohttp.ClientSession() as sess:
            client = LlmClient([_profile(base)], session=sess)
            r = await client.complete([{"role": "user", "content": "hi"}])
            assert r.ok and r.content == "Hallo!"
            assert client.health.ok
    finally:
        await runner.cleanup()


async def test_say_uses_persona_as_system():
    seen = {}
    async def handler(req):
        seen.update(await req.json())
        return _reply(content="yo")
    runner, base = await _serve(handler)
    try:
        async with aiohttp.ClientSession() as sess:
            client = LlmClient([_profile(base)], session=sess)
            await client.say("sag was")
            assert seen["messages"][0]["role"] == "system"
            assert "Test-DJ" in seen["messages"][0]["content"]
    finally:
        await runner.cleanup()


async def test_tool_loop_runs_handler_then_final():
    state = {"n": 0}
    calls = []

    async def handler(req):
        state["n"] += 1
        if state["n"] == 1:
            return _reply(tool_calls=[{
                "id": "c1", "type": "function",
                "function": {"name": "volume", "arguments": '{"percent": 42}'}}])
        # zweite Runde: Tool-Ergebnis muss in der Unterhaltung sein
        msgs = (await req.json())["messages"]
        assert any(m.get("role") == "tool" for m in msgs)
        return _reply(content="Laut.1")
    runner, base = await _serve(handler)

    async def vol_tool(args):
        calls.append(args)
        return {"ok": True}

    from djqwen.dj.llm import ToolSpec
    tools = {"volume": ToolSpec("volume", "v", {"type": "object"}, vol_tool)}
    try:
        async with aiohttp.ClientSession() as sess:
            client = LlmClient([_profile(base)], session=sess)
            r = await client.complete([{"role": "user", "content": "42 Prozent"}],
                                      tools=tools)
            assert calls == [{"percent": 42}]
            assert r.content == "Laut.1"
    finally:
        await runner.cleanup()


async def test_tool_round_limit():
    # Modell will immer ein Tool -> Schleife endet am Limit, letzte Antwort wird geliefert.
    async def handler(req):
        return _reply(tool_calls=[{
            "id": "c", "type": "function",
            "function": {"name": "noop", "arguments": "{}"}}])
    runner, base = await _serve(handler)

    async def noop(args):
        return {"ok": True}

    from djqwen.dj.llm import ToolSpec
    tools = {"noop": ToolSpec("noop", "n", {"type": "object"}, noop)}
    settings = LlmSettings(max_tool_rounds=2, backoff_base_s=0.01)
    try:
        async with aiohttp.ClientSession() as sess:
            client = LlmClient([_profile(base)], settings, session=sess)
            r = await client.complete([{"role": "user", "content": "x"}], tools=tools)
            assert r.tool_calls  # hat nach Limit abgebrochen statt endlos
    finally:
        await runner.cleanup()


async def test_retry_then_success():
    state = {"n": 0}
    async def handler(req):
        state["n"] += 1
        if state["n"] == 1:
            return web.Response(status=500, text="boom")
        return _reply(content="ok jetzt")
    runner, base = await _serve(handler)
    settings = LlmSettings(max_retries=1, backoff_base_s=0.01)
    try:
        async with aiohttp.ClientSession() as sess:
            client = LlmClient([_profile(base)], settings, session=sess)
            r = await client.complete([{"role": "user", "content": "hi"}])
            assert r.ok and r.content == "ok jetzt"
            assert state["n"] == 2
    finally:
        await runner.cleanup()


async def test_unreachable_is_not_fatal():
    settings = LlmSettings(max_retries=0, backoff_base_s=0.01)
    client = LlmClient([_profile(f"http://127.0.0.1:{_free_port()}/v1")], settings)
    try:
        r = await client.complete([{"role": "user", "content": "hi"}])
        assert not r.ok and r.error
        assert not client.health.ok
    finally:
        await client.close()


async def test_no_profile_is_unavailable():
    client = LlmClient([LlmProfile(name="off", base_url="", model="", enabled=False)])
    assert not client.available
    r = await client.say("hallo")
    assert not r.ok and "Profil" in r.error


def test_repr_and_str_never_leak_key():
    p = _profile("http://x/v1")
    assert "sekret-xyz" not in repr(p)
    assert "sekret-xyz" not in str(p)
