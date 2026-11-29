"""The words this rename removes, in one place, so every guard searches for the same thing.

`test_no_legacy_name.py` walks the tree for them. Keeping them here is what lets the guard and every
other reader agree: a needle spelled once cannot drift, and the guard's allowlist has one line to
justify instead of a scattered set of literals.
"""

from __future__ import annotations

LEGACY_NAMES = ("hermes", "hermey")
