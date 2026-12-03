"""Zentrale Schwaerzung von Schluesseln in Fehlermeldungen/Logs (Review-Fund 3)."""

import asyncio
import logging

import pytest

from djqwen.redact import RedactingFormatter, redact


def test_redact_query_keys():
    url = "http://nas:8096/Audio/1/stream?ApiKey=geheim123&Static=true"
    assert redact(url) == "http://nas:8096/Audio/1/stream?ApiKey=***&Static=true"
    assert redact("x api_key=abc y") == "x api_key=*** y"
    assert redact("ws?token=t0k3n'") == "ws?token=***'"
    assert redact("X-Emby-Token: geheim") == "X-Emby-Token: ***"
    assert redact('Authorization: MediaBrowser Client="a", Token="geheim"') \
        == 'Authorization: MediaBrowser Client="a", Token="***"'
    assert redact("nichts drin") == "nichts drin"


def test_logging_formatter_redacts_message_and_traceback():
    fmt = RedactingFormatter("%(message)s")
    try:
        raise ValueError("Kann ?ApiKey=geheim nicht oeffnen")
    except ValueError:
        import sys
        rec = logging.LogRecord("x", logging.ERROR, __file__, 1, "fehler %s", ("token=abc",),
                                sys.exc_info())
    out = fmt.format(rec)
    assert "geheim" not in out and "abc" not in out and "ApiKey=***" in out


def test_setup_logging_uses_redacting_formatter(tmp_path):
    from djqwen.__main__ import setup_logging
    from djqwen.config import Config
    cfg = Config.load(tmp_path / "x.toml", {"DJQWEN_LOG_DIR": str(tmp_path / "logs"),
                                           "DJQWEN_DATA_DIR": str(tmp_path / "d"),
                                           "DJQWEN_CACHE_DIR": str(tmp_path / "c")})
    root = logging.getLogger()
    old = list(root.handlers)
    try:
        setup_logging(cfg)
        assert root.handlers and all(isinstance(h.formatter, RedactingFormatter)
                                     for h in root.handlers)
    finally:
        for h in list(root.handlers):
            root.removeHandler(h)
            h.close()
        for h in old:
            root.addHandler(h)


def test_decoder_error_message_has_no_key():
    from djqwen.audio.decoder import Decoder
    from djqwen.model import MediaError
    with pytest.raises(MediaError) as ei:
        Decoder("http://127.0.0.1:9/Audio/x/stream?ApiKey=geheim42&Static=true",
                open_timeout=2, read_timeout=2)
    assert "geheim42" not in str(ei.value)


async def test_event_bus_redacts_error_events():
    from djqwen.events import EventBus
    from djqwen.model import Event
    bus = EventBus()
    sub = bus.subscribe()
    bus.publish(Event("error", {"message": "x?ApiKey=geheim&a=1", "where": "playback"}))
    ev = await asyncio.wait_for(sub.get(), 1)
    assert ev.data["message"] == "x?ApiKey=***&a=1" and ev.data["where"] == "playback"
