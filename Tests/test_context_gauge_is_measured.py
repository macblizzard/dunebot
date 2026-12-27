"""The composer's context gauge draws only a number the host measured.

`0/1M` appeared beside conversations that plainly had turns in them, because a driver that never
publishes usage answered `used: 0` and the app drew it. The host now answers null there, and the
composer refuses to draw a zero either way — an empty window and an unreported one look identical.
"""

from __future__ import annotations

import pathlib

ROOT = pathlib.Path(__file__).resolve().parents[1]


def test_the_host_says_unreported_rather_than_zero() -> None:
    source = (ROOT / "duned" / "src" / "usage.rs").read_text(encoding="utf-8")
    assert 'if used.is_some() { "last-turn" } else { "unreported" }' in source
    assert 'let used = last.and_then(|turn| turn.get("input_tokens").and_then(Value::as_i64));' in source


def test_the_composer_distinguishes_silence_from_measured_zero() -> None:
    source = (ROOT / "Sources" / "DuneUI" / "ComposerModelPill.swift").read_text(encoding="utf-8")
    assert "guard let used else { return nil }" in source
    assert 'public static let unknownCount = "—"' in source
