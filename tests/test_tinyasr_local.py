"""Unit tests for optional TinyASR local STT backend and engine wiring."""

from __future__ import annotations

from freedive import desktop
from freedive.audio import sherpa_local, tinyasr_local


def test_tinyasr_registered_in_engine_lists():
    assert "tinyasr" in sherpa_local.STT_ENGINE_CHOICES
    assert "tinyasr" in desktop.STT_ENGINES
    assert sherpa_local.normalize_engine_name("tinyasr") == "tinyasr"


def test_language_pack_mapping():
    assert tinyasr_local.pack_for_language("en") == ("en", "en-es-it-pt")
    assert tinyasr_local.pack_for_language("hi") == ("hi", "hi-mr-ur")
    assert tinyasr_local.pack_for_language("te") == ("te", "ta-te-kn-ml")
    assert tinyasr_local.pack_for_language("ru") == ("ru", "en-ru-uk")
    assert tinyasr_local.pack_for_language("auto") == ("en", "en-es-it-pt")
    assert tinyasr_local.pack_for_language("en-US") == ("en", "en-es-it-pt")


def test_join_words_handles_join_flag():
    words = [
        {"text": "Hello"},
        {"text": ",", "join": True},
        {"text": "world"},
        {"text": "!", "join": True},
    ]
    assert tinyasr_local._join_words(words) == "Hello, world!"


def test_transcribe_samples_falls_back_when_lib_missing(monkeypatch):
    monkeypatch.setattr(tinyasr_local, "_LIB", None)
    monkeypatch.setattr(tinyasr_local, "find_library", lambda: None)
    called = {}

    def fake_auto(padded, dur_s):
        called["ok"] = True
        return "fallback works", 12

    monkeypatch.setattr(sherpa_local, "_transcribe_auto", fake_auto)
    text, ms = sherpa_local.transcribe_samples([0.0] * 1600, engine="tinyasr")
    assert called.get("ok") is True
    assert text == "fallback works"
    assert ms == 12
