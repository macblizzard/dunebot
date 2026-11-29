#!/usr/bin/env python3
"""Compatibility entry point for the retired macOS icon generator.

This script used to *draw* `AppIcon.appiconset` from the iOS master: it erased a hairline ring,
rebuilt a compact glyph for 16 px, and clipped each size to a squircle it computed itself. That was
the old mark's geometry, and running it after the brand change regenerated the retired artwork — the
same defect as the drawing script beside it.

There is only one icon writer now: `Tools/release/make_app_icon.py`, which copies the approved
renders in `docs/brand/icons/`. This file just calls it, so an old note that says
`python3 Tools/release/make-app-icons.py` still installs the right artwork instead of silently
reverting it.

Usage:
    python3 Tools/release/make-app-icons.py [--check]
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import make_app_icon  # noqa: E402  (same directory: the one icon writer)

if __name__ == "__main__":
    sys.exit(make_app_icon.main(sys.argv[1:]))
