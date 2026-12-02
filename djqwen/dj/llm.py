"""OpenAI-kompatibler LLM-Client (``/chat/completions``) mit Tools, Retry und Health.

Ein Client, mehrere Profile (PLAN D1): jedes Profil ist eine DJ-Persona mit eigener
``base_url``/``model``/``api_key``/Persona-Prompt. Rein asyncio + aiohttp, damit alles
im Eventloop der App laeuft. Secrets (api_key) werden NIE geloggt.

Tool-Calling: ein kompletter Durchlauf ist eine Schleife aus Modell-Antwort und
Tool-Ausfuehrung (Tool -> Ergebnis -> erneute Anfrage), begrenzt durch
``max_tool_rounds``, damit eine kaputte Persona nicht endlos nachdenkt.
"""

from __future__ import annotations

import asyncio
import dataclasses
import json
import logging
import random
import time
from dataclasses import dataclass, field
from typing import Any, Awaitable, Callable

import aiohttp

log = logging.getLogger(__name__)

# Ein Tool-Handler nimmt die Argumente des Modells und liefert ein JSON-serialisierbares
# Ergebnis (wird dem Modell als tool-Nachricht zurueckgegeben).
ToolHandler = Callable[[dict[str, Any]], Awaitable[Any]]


@dataclass(slots=True)
class LlmProfile:
    """Ein verbindbares Modell inkl. DJ-Persona (PLAN D1/D8)."""

    name: str
    base_url: str                       # z. B. "http://127.0.0.1:11434/v1" oder Cloud
    model: str
    api_key: str = ""
    persona: str = ""                   # System-Prompt: Name, Charakter, Sprachstil
    temperature: float = 0.7
    enabled: bool = True

    def __repr__(self) -> str:  # niemals den api_key verraten
        return f"LlmProfile(name={self.name!r}, model={self.model!r}, base_url={self.base_url!r})"


@dataclass(slots=True)
class LlmSettings:
    """Timeout/Retry/Tool-Grenzen; nur WP5 fuellt sie aus Config/Env (REWRITE §2)."""

    timeout_s: float = 12.0
    max_retries: int = 2                # zusaetzliche Versuche nach Fehler
    backoff_base_s: float = 0.4         # Verdopplung je Versuch (+ Jitter)
    max_tool_rounds: int = 4            # Schutz vor endloser Tool-Schleife
    max_tokens: int = 400
    default_profile: str = ""           # leer = erstes aktives Profil


@dataclass(slots=True)
class ToolSpec:
    """Ein dem Modell angebotenes Werkzeug (OpenAI function-call-Form)."""

    name: str
    description: str
    parameters: dict[str, Any]          # JSON-Schema
    handler: ToolHandler


@dataclass(slots=True)
class LlmReply:
    """Normalisierte Antwort des Modells."""

    content: str = ""
    tool_calls: list[dict[str, Any]] = field(default_factory=list)  # {name, arguments}
    finish_reason: str = ""
    profile: str = ""
    # Falsch, wenn das Modell gar nicht erreichbar war (Notpfad fuer Aufrufer).
    ok: bool = True
    error: str = ""


@dataclass(slots=True)
class LlmHealth:
    ok: bool = False
    detail: str = ""
    checked_at: float = 0.0


class LlmClient:
    """Duenner Client ueber OpenAI-kompatible ``/chat/completions``.

    ``session`` ist injizierbar (Tests nutzen den aiohttp-Testserver). Ohne aktives
    Profil oder ohne Session gilt der Client als nicht verfuegbar und liefert statt
    einer Exception eine ``LlmReply(ok=False)`` – die DJ-Logik faellt auf Templates zurueck.
    """

    def __init__(self, profiles: list[LlmProfile], settings: LlmSettings | None = None,
                 session: aiohttp.ClientSession | None = None) -> None:
        self.profiles = [p for p in profiles]
        self.settings = settings or LlmSettings()
        self._session = session
        self._owns_session = session is None
        self.health = LlmHealth(ok=bool(self.active_profiles()), detail="noch nicht geprueft")

    # ---------------------------------------------------------------- Profile
    def active_profiles(self) -> list[LlmProfile]:
        return [p for p in self.profiles if p.enabled and p.base_url and p.model]

    def profile(self, name: str = "") -> LlmProfile | None:
        act = self.active_profiles()
        if not act:
            return None
        if name:
            return next((p for p in act if p.name == name), None)
        want = self.settings.default_profile
        if want:
            chosen = next((p for p in act if p.name == want), None)
            if chosen:
                return chosen
        return act[0]

    @property
    def available(self) -> bool:
        return bool(self.active_profiles())

    # ---------------------------------------------------------------- Session
    async def _get_session(self) -> aiohttp.ClientSession:
        if self._session is None or self._session.closed:
            self._session = aiohttp.ClientSession()
            self._owns_session = True
        return self._session

    async def close(self) -> None:
        if self._session is not None and self._owns_session and not self._session.closed:
            await self._session.close()
        self._session = None

    # ---------------------------------------------------------------- Anfragen
    def _endpoint(self, p: LlmProfile) -> str:
        base = p.base_url.rstrip("/")
        return f"{base}/chat/completions"

    async def _post_once(self, p: LlmProfile, payload: dict[str, Any]) -> dict[str, Any]:
        session = await self._get_session()
        headers = {"Content-Type": "application/json"}
        if p.api_key:
            headers["Authorization"] = f"Bearer {p.api_key}"
        timeout = aiohttp.ClientTimeout(total=self.settings.timeout_s)
        async with session.post(self._endpoint(p), json=payload,
                                headers=headers, timeout=timeout) as resp:
            if resp.status >= 400:
                body = (await resp.text())[:300]
                raise aiohttp.ClientError(f"HTTP {resp.status}: {body}")
            return await resp.json()

    async def _complete(self, p: LlmProfile, messages: list[dict[str, Any]],
                        tools: list[dict[str, Any]] | None) -> LlmReply:
        payload: dict[str, Any] = {
            "model": p.model,
            "messages": messages,
            "temperature": p.temperature,
            "max_tokens": self.settings.max_tokens,
        }
        if tools:
            payload["tools"] = tools
            payload["tool_choice"] = "auto"

        last_err = ""
        for attempt in range(self.settings.max_retries + 1):
            try:
                data = await self._post_once(p, payload)
                self.health = LlmHealth(ok=True, detail="ok", checked_at=time.time())
                return self._parse(data, p.name)
            except (aiohttp.ClientError, asyncio.TimeoutError, json.JSONDecodeError,
                    KeyError, ValueError) as exc:
                last_err = str(exc) or exc.__class__.__name__
                self.health = LlmHealth(ok=False, detail=last_err[:200], checked_at=time.time())
                if attempt < self.settings.max_retries:
                    delay = self.settings.backoff_base_s * (2 ** attempt)
                    delay += random.uniform(0, self.settings.backoff_base_s)
                    log.warning("LLM %s Versuch %d/%d fehlgeschlagen (%s), erneut in %.2fs",
                                p.name, attempt + 1, self.settings.max_retries + 1,
                                _clean(exc.__class__.__name__), delay)
                    await asyncio.sleep(delay)
        log.warning("LLM %s nicht erreichbar: %s", p.name, _clean(last_err))
        return LlmReply(ok=False, error=last_err, profile=p.name)

    @staticmethod
    def _parse(data: dict[str, Any], profile: str) -> LlmReply:
        choices = data.get("choices") or []
        if not choices:
            return LlmReply(ok=False, error="leere Antwort", profile=profile)
        msg = choices[0].get("message") or {}
        tool_calls: list[dict[str, Any]] = []
        for tc in msg.get("tool_calls") or []:
            fn = tc.get("function") or {}
            raw_args = fn.get("arguments") or "{}"
            try:
                args = json.loads(raw_args) if isinstance(raw_args, str) else dict(raw_args)
            except json.JSONDecodeError:
                args = {}
            tool_calls.append({"id": tc.get("id", ""), "name": fn.get("name", ""),
                               "arguments": args})
        return LlmReply(content=(msg.get("content") or "").strip(),
                        tool_calls=tool_calls,
                        finish_reason=choices[0].get("finish_reason", ""),
                        profile=profile)

    # ---------------------------------------------------------------- Oeffentlich
    async def complete(self, messages: list[dict[str, Any]], *, profile: str = "",
                       tools: dict[str, ToolSpec] | None = None,
                       run_tools: bool = True) -> LlmReply:
        """Ein Chat-Durchlauf. Mit ``tools``+``run_tools`` laeuft die volle
        Tool-Schleife: Modell -> Tool-Aufruf -> Handler -> Ergebnis -> Modell,
        hoechstens ``max_tool_rounds`` Runden."""
        p = self.profile(profile)
        if p is None:
            return LlmReply(ok=False, error="kein aktives LLM-Profil")
        specs = tools or {}
        openai_tools = [
            {"type": "function", "function": {
                "name": s.name, "description": s.description,
                "parameters": s.parameters}}
            for s in specs.values()
        ] or None

        convo = list(messages)
        rounds = 0
        while True:
            reply = await self._complete(p, convo, openai_tools)
            if not reply.ok or not reply.tool_calls or not run_tools or not specs:
                return reply
            # Assistant-Nachricht mit Tool-Calls in die Unterhaltung einfügen.
            convo.append({
                "role": "assistant",
                "content": reply.content or None,
                "tool_calls": [
                    {"id": tc["id"] or f"call_{i}", "type": "function",
                     "function": {"name": tc["name"],
                                  "arguments": json.dumps(tc["arguments"])}}
                    for i, tc in enumerate(reply.tool_calls)],
            })
            rounds += 1
            for i, tc in enumerate(reply.tool_calls):
                spec = specs.get(tc["name"])
                if spec is None:
                    result: Any = {"error": f"unbekanntes Tool {tc['name']!r}"}
                else:
                    try:
                        result = await spec.handler(tc["arguments"])
                    except Exception as exc:  # noqa: BLE001 – Toolfehler haerten den DJ nicht
                        log.warning("Tool %s fehlgeschlagen: %s", tc["name"],
                                    _clean(exc.__class__.__name__))
                        result = {"error": f"{exc.__class__.__name__}"}
                convo.append({"role": "tool",
                              "tool_call_id": tc["id"] or f"call_{i}",
                              "name": tc["name"],
                              "content": json.dumps(result, ensure_ascii=False, default=str)})
            if rounds >= self.settings.max_tool_rounds:
                # Kein drittes Anstossen mehr – letzte Tool-Runde fuehrt nicht zur Antwort.
                log.info("LLM %s: Tool-Runden-Limit (%d) erreicht", p.name, rounds)
                return reply
        return reply

    async def say(self, prompt: str, *, profile: str = "",
                  system: str = "") -> LlmReply:
        """Bequemer Einzeltext (Moderation): Persona-Prompt + optionaler Systemzusatz."""
        p = self.profile(profile)
        sys_prompt = (p.persona if p else "") + ("\n" + system if system else "")
        messages: list[dict[str, Any]] = []
        if sys_prompt.strip():
            messages.append({"role": "system", "content": sys_prompt.strip()})
        messages.append({"role": "user", "content": prompt})
        return await self.complete(messages, profile=profile)

    async def check(self, *, profile: str = "") -> LlmHealth:
        """Leichter Self-Test (PLAN G2): kurze Nachricht, keine Tools."""
        if not self.available:
            self.health = LlmHealth(ok=False, detail="kein Profil", checked_at=time.time())
            return self.health
        reply = await self.complete(
            [{"role": "user", "content": "ping"}], profile=profile, run_tools=False)
        self.health = LlmHealth(ok=reply.ok, detail=reply.error or "ok",
                                checked_at=time.time())
        return self.health


def _clean(text: str) -> str:
    """Fehlermeldungen koennten URLs mit Keys enthalten – kurz und ohne Scheme halten."""
    return (text or "")[:200].replace("\n", " ")
