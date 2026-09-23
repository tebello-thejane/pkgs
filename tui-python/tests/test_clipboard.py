#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["pytest", "textual"]
# ///
"""Clipboard backend selection order and payloads (SPEC-tui §8)."""
from __future__ import annotations

import base64
import sys

import pytest

from _load import load_module

m = load_module()


def choose(env, present=(), force=None):
    present = set(present)
    return m.choose_clipboard(env, exists=lambda p: p in present, which=lambda n: f"/usr/bin/{n}" if n in present else None, force=force, write=lambda s: None)


def test_wsl_prefers_clip_exe():
    c = choose({"WSL_INTEROP": "/run/WSL/1_interop", "WAYLAND_DISPLAY": "wayland-0", "DISPLAY": ":0"}, present={m.CLIP_EXE, "wl-copy", "xclip"})
    assert c.name == "clip" and c.argv == [m.CLIP_EXE]


def test_wsl_detected_by_binfmt_file_too():
    c = choose({}, present={m.CLIP_EXE, "/proc/sys/fs/binfmt_misc/WSLInterop"})
    assert c.name == "clip"


def test_wayland_then_x_then_osc52():
    assert choose({"WAYLAND_DISPLAY": "wayland-0", "DISPLAY": ":0"}, present={"wl-copy", "xclip"}).name == "wl"
    assert choose({"DISPLAY": ":0"}, present={"xclip"}).argv == ["/usr/bin/xclip", "-selection", "clipboard"]
    assert choose({"DISPLAY": ":0"}, present={"xsel"}).argv == ["/usr/bin/xsel", "--clipboard", "--input"]
    assert choose({"DISPLAY": ":0"}, present=set()).name == "osc52"
    assert choose({}, present={"wl-copy", "xclip"}).name == "osc52"


def test_force_overrides_detection_and_rejects_unknown():
    assert choose({"WSL_INTEROP": "x"}, present={m.CLIP_EXE, "xclip"}, force="osc52").name == "osc52"
    assert choose({}, present={"xclip"}, force="x").name == "x"
    with pytest.raises(ValueError):
        choose({}, force="pbcopy")


def test_osc52_payload_is_base64_in_escape_sequence():
    out = []
    c = m.Osc52Clipboard(write=out.append)
    c.copy("sudo snap remove glow\n")
    assert out == ["\x1b]52;c;" + base64.b64encode(b"sudo snap remove glow").decode() + "\x07"]


def test_process_clipboard_strips_trailing_newline(tmp_path):
    sink = tmp_path / "sink"
    script = tmp_path / "catit"
    script.write_text(f"#!/bin/sh\ncat > '{sink}'\n")
    script.chmod(0o755)
    m.ProcessClipboard("test", [str(script)]).copy("cargo uninstall ekphos\n")
    assert sink.read_bytes() == b"cargo uninstall ekphos"


def test_recording_clipboard():
    c = m.RecordingClipboard()
    c.copy("a")
    c.copy("b")
    assert c.texts == ["a", "b"] and c.name == "recording"


if __name__ == "__main__":
    sys.exit(pytest.main([__file__, "-v", *sys.argv[1:]]))
