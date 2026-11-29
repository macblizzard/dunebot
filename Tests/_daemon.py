"""Locate the Rust daemon crate without depending on what it is called.

The daemon lives in its own crate at the repo root, next to `Sources/` and `Apps/`. Its directory
and the files inside it are being renamed with the rest of the product, so the tests that read it
find the crate by its manifest rather than by a hard-coded directory name, and a module that names
a file the rename has not reached yet skips instead of failing to import.
"""

from __future__ import annotations

import pathlib

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[1]


def daemon_root() -> pathlib.Path:
    """The one crate at the repo root: the directory holding `Cargo.toml`."""
    crates = sorted(p for p in ROOT.iterdir() if (p / "Cargo.toml").is_file())
    if len(crates) != 1:
        raise RuntimeError(f"expected one daemon crate at {ROOT}, found {crates}")
    return crates[0]


DAEMON = daemon_root()


def require(path: pathlib.Path) -> None:
    """Skip the module when a file it reads at import time has not been renamed yet."""
    if not path.exists():
        pytest.skip(
            f"{path.relative_to(ROOT)} does not exist yet: it moves with the daemon rename",
            allow_module_level=True,
        )
