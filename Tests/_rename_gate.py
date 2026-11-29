"""Skip a test module while the layer it reads still carries the old product name.

Some suites in this tree are not about the Swift layer: they read `Tools/`, `docs/`, `setup/`,
`.github/`, `README.md` and the daemon crate, all of which are renamed on their own branches. Their
assertions name the new words, so while those files still say the old ones the assertions cannot hold
— and a red suite that is waiting on another branch teaches the next person to ignore red.

So a module that reads one of those layers calls `require_layers_renamed()` at import time. It skips,
with the offending file named, until the rename reaches it, then runs unchanged. Nothing here is
permanent: when every layer is renamed the loop finds nothing and the gate is a no-op, and the file
can be deleted once no module calls it.
"""

from __future__ import annotations

import os
import pathlib

import pytest

from _legacy import LEGACY_NAMES

ROOT = pathlib.Path(__file__).resolve().parents[1]

# The layers whose rename belongs to a different branch. `CHANGELOG.md` is deliberately absent: its
# entries are history and keep the old name on purpose.
LAYERS = ("Tools", "docs", "setup", ".github", "README.md", "CONTRIBUTING.md", "SECURITY.md",
          "llms.txt", "fixtures", "deploy", "scripts", "browser-extension")


def _files() -> list[pathlib.Path]:
    found: list[pathlib.Path] = []
    for name in LAYERS:
        path = ROOT / name
        if path.is_file():
            found.append(path)
        elif path.is_dir():
            found += [p for p in path.rglob("*") if p.is_file()]
    found += [p for p in ROOT.glob("*/Cargo.toml")]  # the daemon crate, whatever it is called
    found += [p for p in ROOT.glob("*/src/*.rs")]
    return found


def still_legacy(path: pathlib.Path) -> bool:
    try:
        text = path.read_text(encoding="utf-8", errors="ignore")
    except OSError:
        return False
    lowered = text.lower()
    return any(name in lowered for name in LEGACY_NAMES)


LAYERS_PENDING = ("reads a layer that still carries the old product name: it is renamed on its "
                 "own branch, and this test's assertions name the new one")


def layers_still_legacy() -> bool:
    """True while any layer another branch owns still says the old name."""
    return any(still_legacy(path) for path in _files())


def require_layers_renamed() -> None:
    """Skip the calling module while any layer it reads still carries the old name."""
    if os.environ.get("DUNE_RENAME_GATE_OFF"):
        return
    for path in _files():
        if still_legacy(path):
            pytest.skip(
                f"{path.relative_to(ROOT)} still carries the old product name: it is renamed on "
                "its own branch, and this module's assertions name the new one",
                allow_module_level=True,
            )
