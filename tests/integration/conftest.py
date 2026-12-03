"""Fixtures: echter Core + API-Testclient gegen Fake-Dienste (djqwen.api.testing)."""

from __future__ import annotations

import pytest

from djqwen.api.testing import Harness


@pytest.fixture
async def harness(tmp_path, monkeypatch):
    h = await Harness(tmp_path, monkeypatch).start()
    try:
        yield h
    finally:
        await h.close()


@pytest.fixture
async def make_harness(tmp_path, monkeypatch):
    made: list[Harness] = []

    async def _make(**kw) -> Harness:
        h = await Harness(tmp_path, monkeypatch, **kw).start()
        made.append(h)
        return h

    try:
        yield _make
    finally:
        for h in made:
            await h.close()
