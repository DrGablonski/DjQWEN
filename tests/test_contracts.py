"""Vertraege zwischen Paketen, Kern und App, die sonst nur als Prosa existierten.

Schlaegt hier etwas fehl, ist das meist eine *bewusste* Vertragsaenderung: dann den Test
anpassen **und** die Gegenseite (Swift-App, ci/swift-e2e, ci/e2e) mitziehen.
"""

from __future__ import annotations

import ast
import re
from pathlib import Path

from djqwen.model import Event, PlayState, QueueItem, RepeatMode, SourceKind, Track, TrackRef

ROOT = Path(__file__).resolve().parent.parent
PKG = ROOT / "djqwen"

# --------------------------------------------------------------------------- Paketgrenzen
# Fachpakete importieren sich nicht quer – nur ueber djqwen.model (+ djqwen.redact).
# Zusammengesteckt wird alles in app.py/api/ (WP5). Erlaubte Ausnahmen stehen hier.
LEAF_PACKAGES = {"audio", "playback", "sources", "library", "dj", "analysis"}
ALWAYS_ALLOWED = {"model", "redact"}
EXTRA_ALLOWED = {"playback": {"audio"}, "dj": {"analysis"}}


def _djqwen_imports(path: Path) -> set[str]:
    """Erstes Unterpaket von djqwen, das ``path`` importiert (absolut oder relativ)."""
    pkg_parts = path.relative_to(PKG).parts[:-1]
    out: set[str] = set()
    for node in ast.walk(ast.parse(path.read_text(encoding="utf-8"))):
        names: list[str] = []
        if isinstance(node, ast.Import):
            names = [a.name for a in node.names]
        elif isinstance(node, ast.ImportFrom):
            if node.level:
                base = list(pkg_parts[: len(pkg_parts) - node.level + 1])
                mod = ".".join(["djqwen", *base, *(node.module.split(".") if node.module else [])])
                names = [mod] if node.module else [f"{mod}.{a.name}" for a in node.names]
            elif node.module:
                names = [node.module]
        for name in names:
            parts = name.split(".")
            if parts[0] == "djqwen" and len(parts) > 1:
                out.add(parts[1])
    return out


def test_paketgrenzen():
    verstoesse = []
    for pkg in sorted(LEAF_PACKAGES):
        allowed = {pkg} | ALWAYS_ALLOWED | EXTRA_ALLOWED.get(pkg, set())
        for path in sorted((PKG / pkg).rglob("*.py")):
            for target in _djqwen_imports(path) - allowed:
                verstoesse.append(f"{path.relative_to(ROOT)} importiert djqwen.{target}")
    assert not verstoesse, "Paketgrenze verletzt (nur ueber djqwen.model koppeln):\n" + \
        "\n".join(verstoesse)


# --------------------------------------------------------------------------- model.py
# model.py darf nur erweitert werden: JSON-Schluessel und Enum-Werte nie entfernen/umbenennen
# (die Swift-App dekodiert sie, gespeicherte Queues/Payloads in der DB auch).
TRACK_KEYS = {"album", "artist", "artwork_url", "duration", "extra", "genres", "loudness_lufs",
              "ref", "source", "title", "year"}
QUEUE_ITEM_KEYS = {"added_at", "id", "origin", "track"}
EVENT_KEYS = {"data", "ts", "type"}


def test_model_json_nur_erweitern():
    track = Track(ref=TrackRef.parse("youtube:abc"), title="t", artist="a")
    assert TRACK_KEYS <= set(track.to_json())
    assert QUEUE_ITEM_KEYS <= set(QueueItem(track=track).to_json())
    assert EVENT_KEYS <= set(Event(type="state", data={}).to_json())
    assert {"jellyfin", "youtube", "file"} <= {k.value for k in SourceKind}
    assert {"stopped", "loading", "playing", "paused"} <= {k.value for k in PlayState}
    assert {"off", "one", "all"} <= {k.value for k in RepeatMode}


# --------------------------------------------------------------------------- HTTP-API v1
ROUTES = {
    ("DELETE", "/api/v1/dj/ask"),
    ("POST", "/api/v1/queue/edit"),
    ("GET", "/healthz"), ("GET", "/api/v1/events"),
    ("GET", "/api/v1/state"),
    ("POST", "/api/v1/player/seek"), ("POST", "/api/v1/player/volume"),
    ("POST", "/api/v1/player/mode"), ("POST", "/api/v1/player/{action}"),
    ("POST", "/api/v1/play"), ("GET", "/api/v1/search"),
    ("GET", "/api/v1/queue"), ("DELETE", "/api/v1/queue"), ("DELETE", "/api/v1/queue/{id}"),
    ("POST", "/api/v1/queue/{id}/move"),
    ("GET", "/api/v1/library/{kind}"), ("GET", "/api/v1/library/albums/{id}"),
    ("GET", "/api/v1/library/playlists/{id}"),
    ("GET", "/api/v1/playlists"), ("POST", "/api/v1/playlists"),
    ("GET", "/api/v1/playlists/{name}"), ("DELETE", "/api/v1/playlists/{name}"),
    ("POST", "/api/v1/playlists/{name}/tracks"),
    ("DELETE", "/api/v1/playlists/{name}/tracks/{ref}"),
    ("GET", "/api/v1/cache"), ("POST", "/api/v1/cache/{ref}/pin"),
    ("DELETE", "/api/v1/cache/{ref}"),
    ("GET", "/api/v1/history"), ("GET", "/api/v1/stats"), ("POST", "/api/v1/dj/ask"),
    ("GET", "/api/v1/settings"), ("PATCH", "/api/v1/settings"),
    ("GET", "/api/v1/artwork/{ref}"),
}


def _server_routes(app) -> set[tuple[str, str]]:
    out = set()
    for route in app.router.routes():
        if route.method in ("HEAD", "*"):
            continue
        out.add((route.method, route.resource.canonical))
    return out


async def test_routen_tabelle(tmp_path, monkeypatch):
    """Neue/entfernte Endpunkte sind Vertragsaenderungen: hier, in der App und in ci/e2e."""
    from djqwen.api.testing import Harness
    harness = await Harness(tmp_path, monkeypatch).start()
    try:
        assert _server_routes(harness.client.server.app) == ROUTES
    finally:
        await harness.close()


SWIFT_CLIENT = ROOT / "macapp" / "Sources" / "DjQwen" / "Core" / "APIClient.swift"
_SWIFT_CALL = re.compile(
    r'(?:\b(get)\(|\b(?:send|fire|makeRequest)\("([A-Z]+)",\s*)"(/[^"]*)"')


def _swift_calls() -> set[tuple[str, str]]:
    calls = set()
    for m in _SWIFT_CALL.finditer(SWIFT_CLIENT.read_text(encoding="utf-8")):
        method = "GET" if m.group(1) else m.group(2)
        path = re.sub(r"\\\([^)]*\)+", "{x}", m.group(3))
        calls.add((method, "/api/v1" + path))
    return calls


def _matches(template: str, path: str) -> bool:
    pattern = re.sub(r"\\\{[^}]+\\\}", "[^/]+", re.escape(template))
    return re.fullmatch(pattern, path.replace("{x}", "seg")) is not None


def test_swift_client_ruft_nur_existierende_routen():
    calls = _swift_calls()
    assert len(calls) >= 20, "Parser fuer APIClient.swift findet die Aufrufe nicht mehr"
    fehlend = sorted(f"{m} {p}" for m, p in calls
                     if not any(m == rm and _matches(rp, p) for rm, rp in ROUTES))
    assert not fehlend, "APIClient.swift ruft Endpunkte, die der Kern nicht hat:\n" + \
        "\n".join(fehlend)


# --------------------------------------------------------------------------- CI
def test_forgejo_workflow_ohne_pull_request_trigger():
    """Der Runner laeuft im Host-Modus als root: kein Code aus Forks."""
    text = (ROOT / ".forgejo" / "workflows" / "ci.yml").read_text(encoding="utf-8")
    code = "\n".join(line.split("#", 1)[0] for line in text.splitlines())
    assert "pull_request" not in code
