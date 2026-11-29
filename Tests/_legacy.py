"""The words this rename removes, in one place, so every guard searches for the same thing.

`test_no_legacy_name.py` walks the tree for them, and `_rename_gate.py` uses them to tell whether a
layer another branch owns has been renamed yet. Keeping them here is what lets those two agree: a
needle spelled once cannot drift, and the guard's allowlist has one line to justify instead of a
scattered set of literals.
"""

from __future__ import annotations

LEGACY_NAMES = ("hermes", "hermey")
