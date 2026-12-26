#!/usr/bin/env python3
"""Summarise DUNE_SCROLL_METER logs without exporting message contents.

Capture each run with DUNE_SCROLL_METER=1 on the same device, OS, app build
configuration, host/session fixture, row count and scripted interaction. Start
with a fresh app process for each run and keep the capture window comparable.
Use one file per run; do not concatenate captures from different workloads.

    python3 Tools/bench_transcript.py baseline.log candidate.log

The meter emits rolling windows (currently every 240 transcript builds).
Only complete, recognised windows are included. Old logs can lack newer
counters; those metrics are absent, never treated as zero. Report per-build
work as well as observed worst slice and cache/publication ratios. These
diagnostics do not replace Instruments CPU, RSS, animation hitch or energy
measurements, and do not establish device performance by themselves.
"""
from __future__ import annotations

import argparse
import json
import re
from pathlib import Path
from typing import Iterable

_MARKER = "transcript build x"
_NUMBER = r"\d+(?:\.\d+)?"
# Keep the stable, initial portion required, and recognise optional counters by
# their explicit labels. Never include the free-text worst-slice note.
_BASE = re.compile(
    rf"transcript build x(?P<builds>\d+): regroup (?P<grouping_ms>{_NUMBER}) ms over (?P<rows_walked>\d+) rows"
    rf" \((?P<appended>\d+) appended, (?P<prepended>\d+) prepended, (?P<replaced>\d+) replaced, "
    rf"(?P<unchanged>\d+) unchanged\), visible (?P<visibility_ms>{_NUMBER}) ms / (?P<visibility_rows>\d+)"
    rf" rows, markdown (?P<markdown_ms>{_NUMBER}) ms \((?P<markdown_hits>\d+) hit/(?P<markdown_misses>\d+) miss\),"
    rf" payload (?P<payload_ms>{_NUMBER}) ms / (?P<payload_calls>\d+) calls / "
    rf"(?P<payload_kib>\d+) KiB, worst slice (?P<worst_slice_ms>{_NUMBER}) ms"
)
_OPTIONAL = (
    re.compile(r", pages (?P<pages>\d+)"),
    re.compile(r"historical projection (?P<projection_hits>\d+) hit/(?P<projection_misses>\d+) miss \((?P<assembled_rows>\d+) rows assembled\)"),
    re.compile(r"drafts (?P<draft_hits>\d+) hit/(?P<draft_measured>\d+) measured"),
    re.compile(r"live reply (?P<reply_deltas>\d+) deltas/(?P<reply_frames>\d+) frames, thought (?P<thought_deltas>\d+)/(?P<thought_publications>\d+) publications"),
)
_RATIOS = {
    "markdown_hit_fraction": ("markdown_hits", "markdown_misses", True),
    "projection_hit_fraction": ("projection_hits", "projection_misses", True),
    "draft_hit_fraction": ("draft_hits", "draft_measured", True),
    "reply_frames_per_delta": ("reply_frames", "reply_deltas", False),
    "thought_publications_per_delta": ("thought_publications", "thought_deltas", False),
}


def parse(line: str) -> dict[str, float] | None:
    if _MARKER not in line:
        return None
    base = _BASE.search(line)
    if not base or not int(base["builds"]):
        raise ValueError("unrecognised or empty transcript meter window")
    fields = base.groupdict()
    # Search after the initial required format only, never for unrelated log
    # prefixes. Skip the worst-slice note, which may contain arbitrary text.
    tail = line[base.end():]
    if tail.startswith(" ["):
        end = tail.find("]")
        if end < 0:
            raise ValueError("unterminated worst-slice note")
        tail = tail[end + 1:]
    for pattern in _OPTIONAL:
        match = pattern.search(tail)
        if match:
            fields.update(match.groupdict())
    return {key: float(value) if "." in value else int(value)
            for key, value in fields.items()}


def summarise(lines: Iterable[str]) -> dict:
    windows = []
    for number, line in enumerate(lines, 1):
        try:
            window = parse(line)
        except ValueError as exc:
            raise ValueError(f"line {number}: {exc}") from None
        if window is not None:
            windows.append(window)
    if not windows:
        raise ValueError("no transcript meter windows found; enable DUNE_SCROLL_METER and capture long enough")
    builds = sum(w["builds"] for w in windows)
    result = {
        "windows": len(windows),
        "builds": builds,
        "worst_slice_ms_max": max(w["worst_slice_ms"] for w in windows),
        "metrics": {},
        "ratios": {},
    }
    metrics = result["metrics"]
    keys = sorted(set().union(*(w.keys() for w in windows)) - {"builds", "worst_slice_ms"})
    for key in keys:
        present = [w for w in windows if key in w]
        total = sum(w[key] for w in present)
        sampled_builds = sum(w["builds"] for w in present)
        metrics[key] = {
            "total": round(total, 6),
            "sampled_builds": sampled_builds,
            "per_build": round(total / sampled_builds, 6),
        }
    for name, (numerator, denominator, include_num) in _RATIOS.items():
        present = [w for w in windows if numerator in w and denominator in w]
        if not present:
            continue
        num = sum(w[numerator] for w in present)
        den = sum(w[denominator] for w in present) + (num if include_num else 0)
        if den:
            result["ratios"][name] = {
                "value": round(num / den, 6),
                "sampled_builds": sum(w["builds"] for w in present),
            }
    return result


def compare(baseline: dict, candidate: dict) -> dict:
    """Compare complete-coverage per-build metrics only; undefined deltas are omitted."""
    delta = {}
    for name, before in baseline["metrics"].items():
        after = candidate["metrics"].get(name)
        if (after is None or not before["per_build"]
                or before["sampled_builds"] != baseline["builds"]
                or after["sampled_builds"] != candidate["builds"]):
            continue
        delta[name] = round((after["per_build"] / before["per_build"] - 1) * 100, 2)
    return delta


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path, nargs="?")
    args = parser.parse_args()
    try:
        with args.baseline.open(encoding="utf-8", errors="replace") as source:
            baseline = summarise(source)
        result = {"baseline": baseline}
        if args.candidate:
            with args.candidate.open(encoding="utf-8", errors="replace") as source:
                candidate = summarise(source)
            result.update(candidate=candidate, per_build_change_percent=compare(baseline, candidate))
    except (OSError, ValueError) as exc:
        parser.exit(2, f"bench_transcript: {exc}\n")
    print(json.dumps(result, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
