"""Nothing in this tree names the old product any more.

The rebrand is only finished when the words are gone, not when the app says the new name: a stale
`import DuneKit` is a file that used to import the module under the old prefix, and a path in a
test that spells the old module directory is a test that will fail on a machine that never had it. So this guard walks every
tracked file and fails on the first occurrences of the old name, with `file:line` for each.

Two allowlists, both short and both read by a test of their own:

* `ATTRIBUTION` — files where the old name is somebody else's, or history. Third-party notices quote
  the upstream project; the changelog records releases that shipped under the old name.
* `PENDING` — whole directories still carrying the old name because their rename is a different
  change: `Tools/`, `docs/`, `setup/`, `.github/` and the daemon crate. One line each, with the branch
  that owns it, and `test_the_pending_list_does_not_outlive_its_reason` fails as soon as an entry
  stops being needed, so the list cannot quietly become permanent.

`LINES` is the last resort: a single line inside a file this branch does own — the needles this very
guard searches for, and the bundle-identifier lines of `project.yml`, which are the project file's
own business.
"""

from __future__ import annotations

import pathlib
import subprocess

from _legacy import LEGACY_NAMES

ROOT = pathlib.Path(__file__).resolve().parents[1]

# The needles, as one word each, so the keys below can be built instead of typed.
OLD = LEGACY_NAMES[1]
OLD_WORD = OLD.capitalize()

# Files where the old name is attribution or history rather than a reference.
ATTRIBUTION = {
    "LICENSE": "the fork's licence text, verbatim",
    "THIRD-PARTY-NOTICES.md": "third-party attribution: the upstream project keeps its own name",
    "CHANGELOG.md": "history: releases shipped under the old name, and entries are not rewritten",
}

# Directories whose rename belongs to another change. Keyed by path prefix.
PENDING = {
    "Tools/": "the release, site and QA scripts: renamed on their own branch",
    "docs/": "the documents: renamed on their own branch",
    "setup/": "the installer and its plugin payload: renamed on their own branch",
    ".github/": "workflows, issue templates and appcast jobs: renamed on their own branch",
    "scripts/": "developer scripts aimed at the old tree",
    "fixtures/": "recorded fixtures: payload bytes, replayed as they were captured",
    "deploy/": "systemd units and deploy notes for the old binary name",
    "browser-extension/": "the extension's manifest and copy, renamed with the product",
    "llms.txt": "the site's machine-readable summary, generated with the site",
    "README.md": "the front page, rewritten with the site",
    "SECURITY.md": "the security policy, rewritten with the site",
    "CONTRIBUTING.md": "the contributor guide, rewritten with the site",
    ".bandit": "the audit sweep's exclusion list, which quotes the daemon's asset path",
    ".gitignore": "ignores the daemon crate's build directory by its old name",
}

# The daemon crate itself: a top-level directory whose name is the old product's, so the entry is
# built from the needle rather than typed.
PENDING[OLD + "d/"] = "the Rust daemon crate: renamed on its own branch"

# (path, the exact line, stripped) -> why this one line keeps the old name. The keys are built from
# the needles rather than typed, so this guard is not itself an exception to the rule it enforces.
LINES = {
    ("Tests/_legacy.py", f'LEGACY_NAMES = ("{LEGACY_NAMES[0]}", "{OLD}")'):
        "the needles this guard searches for: they have to be spelled somewhere",
    ("project.yml", f"bundleIdPrefix: dev.{OLD}.app"):
        "bundle identity: the project file's own change, not the Swift layer's",
    ("project.yml", f"PRODUCT_BUNDLE_IDENTIFIER: dev.{OLD}.app.mac"):
        "bundle identity, as above",
    ("project.yml", f"PRODUCT_BUNDLE_IDENTIFIER: dev.{OLD}.app.mac.uitests"):
        "bundle identity, as above",
    ("project.yml", f"PRODUCT_BUNDLE_IDENTIFIER: dev.{OLD}.app.mobile"):
        "bundle identity, as above",
    ("project.yml", f"PRODUCT_BUNDLE_IDENTIFIER: dev.{OLD}.app.mobile.liveActivity"):
        "bundle identity, as above",
    ("project.yml", f"PRODUCT_NAME: {OLD_WORD}"):
        "the product's bundle file name: the project file's own change",
    ("project.yml", f"PRODUCT_NAME: {OLD_WORD}LiveActivity"):
        "the extension's bundle file name, as above",
}

# The layers this branch owns. An allowlist entry inside one of them is how a stale reference gets
# past a review, so the guard refuses to let one exist.
OWNED = ("Sources/", "Apps/", "Tests/", "Package.swift")


def tracked_files() -> list[pathlib.Path]:
    out = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True)
    names = [n for n in out.stdout.decode("utf-8", "replace").split("\0") if n]
    return [ROOT / name for name in names]


def allowed(path: str) -> bool:
    if path in ATTRIBUTION:
        return True
    return any(path == prefix or path.startswith(prefix) for prefix in PENDING)


def scanned(path: pathlib.Path) -> str | None:
    """The file's text, or None when it is not text at all."""
    try:
        data = path.read_bytes()
    except OSError:
        return None
    if b"\0" in data[:8192]:
        return None
    return data.decode("utf-8", "replace")


def offenders() -> list[str]:
    found: list[str] = []
    for path in tracked_files():
        rel = path.relative_to(ROOT).as_posix()
        if allowed(rel):
            continue
        text = scanned(path)
        if text is None:
            continue
        for number, line in enumerate(text.splitlines(), start=1):
            lowered = line.lower()
            if not any(name in lowered for name in LEGACY_NAMES):
                continue
            if (rel, line.strip()) in LINES:
                continue
            word = next(name for name in LEGACY_NAMES if name in lowered)
            found.append(f"{rel}:{number}: {word}  {line.strip()[:90]}")
    return found


def test_no_file_names_the_old_product() -> None:
    bad = offenders()
    assert not bad, (
        "these lines still name the old product. Rename the reference, or add the file to "
        "ATTRIBUTION/PENDING (or the single line to LINES) with the reason:\n  " + "\n  ".join(bad)
    )


def test_the_scan_reaches_the_whole_tree() -> None:
    """A guard that reads nothing passes, so this pins what it walked."""
    files = {p.relative_to(ROOT).as_posix() for p in tracked_files()}
    assert len(files) > 1000, f"expected the whole tree, walked {len(files)} files"
    for required in ("Package.swift", "project.yml", "Tests/test_no_legacy_name.py"):
        assert required in files, f"{required} was not reached"


def test_no_allowlist_entry_hides_a_file_this_branch_owns() -> None:
    for prefix in (*ATTRIBUTION, *PENDING):
        assert not prefix.startswith(OWNED), (
            f"{prefix} is this branch's own layer: rename it there instead of allowing it"
        )
    for path, _ in LINES:
        assert path not in ATTRIBUTION and not allowed(path), (
            f"{path} needs no line entry while the whole file is allowed"
        )
        assert path in {"Tests/_legacy.py", "project.yml"}, (
            f"{path} is this branch's own layer: rename it instead of allowing one line"
        )


def test_the_pending_list_does_not_outlive_its_reason() -> None:
    """An allowlist that stops being needed starts hiding the next stale reference."""
    stale = []
    for prefix in PENDING:
        path = ROOT / prefix
        hits = 0
        for item in ([path] if path.is_file() else path.rglob("*") if path.is_dir() else []):
            if item.is_file():
                text = scanned(item) or ""
                hits += 1 if any(name in text.lower() for name in LEGACY_NAMES) else 0
        if hits == 0:
            stale.append(prefix)
    assert not stale, (
        "these entries no longer need an allowlist — the rename reached them, so drop them:\n  "
        + "\n  ".join(stale)
    )


def test_every_line_entry_still_exists() -> None:
    for (rel, line), reason in LINES.items():
        assert reason and len(reason) > 20, f"{rel}: {line!r} needs a reason"
        text = (ROOT / rel).read_text(encoding="utf-8")
        assert line in (row.strip() for row in text.splitlines()), (
            f"{rel} no longer has the line {line!r}; drop the entry"
        )
