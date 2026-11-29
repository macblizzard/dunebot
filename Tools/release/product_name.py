#!/usr/bin/env python3
"""The product's shipping name, read from the project rather than typed into each tool.

A rename touches one file — `project.yml` — and every release tool has to agree with it. Hardcoding
the name in `build_on_mac.sh`, the publishers and the manifests is how an artifact, a GitHub release
title and the app's own Dock label come to disagree after the next rename.

`CFBundleDisplayName` wins because it is the name a person sees (Finder, Dock, iOS); `PRODUCT_NAME`
is the bundle file's name and is what the build tree actually produces, so it is the fallback when a
target declares no display name. The final fallback is the current brand, so a fork that trims the
plist keys still publishes something sensible instead of an empty filename.

Usage:
    python3 Tools/release/product_name.py          # prints the name, for a shell script
"""

from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROJECT_YML = ROOT / "project.yml"
FALLBACK = "Dunebot"


def _first_scalar(text: str, key: str) -> str | None:
    """The first plain `key: value` in the YAML, quotes stripped.

    `project.yml` is XcodeGen's flat settings file, and pulling PyYAML into a release script that
    runs on a bare macOS runner (and in this repo's Python tests) is a dependency for one string.
    The pattern matches `CFBundleDisplayName: Dunebot` and `PRODUCT_NAME: "Dunebot"` only; a nested
    key with the same spelling would be a project defect, not a name resolution.
    """
    found = re.search(
        rf"^\s*{re.escape(key)}\s*:\s*(?P<value>\"[^\"]*\"|'[^']*'|[^#\n]+?)\s*$",
        text,
        re.MULTILINE,
    )
    if not found:
        return None
    value = found.group("value").strip().strip("\"'").strip()
    return value or None


def product_name(project: Path | str | None = None) -> str:
    """The product's name: display name, else the bundle file name, else `Dunebot`."""
    path = Path(project) if project is not None else PROJECT_YML
    try:
        text = path.read_text(encoding="utf-8")
    except OSError:
        return FALLBACK
    return _first_scalar(text, "CFBundleDisplayName") or _first_scalar(text, "PRODUCT_NAME") or FALLBACK


if __name__ == "__main__":
    print(product_name())
