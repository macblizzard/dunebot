"""The product word a person reads is Dunebot; `Dune` is the code's own prefix, never copy.

The rename moved every module, type and file onto the `Dune` prefix — `DuneKit`, `DuneMac`,
`DuneTurnAttributes` — and that prefix is deliberately short: it is what a reviewer reads in a diff,
not what anyone reads in the app. The product is **Dunebot**. A string literal that says `Dune` on
its own has leaked the prefix into a label: a window title, an alert, a menu item, a log header.

So this guard reads string literals only, with a real Swift lexer, and asks one narrow question: does
a literal hold the bare prefix? `"Dune"` yes; `"DuneKit"`, `"DuneMac"`, `"DuneTurnAttributes"`,
`"Sources/DuneUI/ToolCard.swift"` no — those are identifiers and are not this guard's business.

Comments are skipped on purpose: a comment may name a type, and a guard that read comments would flag
every explanation of the module layout.
"""

from __future__ import annotations

import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parent.parent
SCAN_ROOTS = [ROOT / "Sources", ROOT / "Apps"]

# The bare prefix: not part of an identifier, so `DuneUI` and `DuneGlassBody` never match.
NAME = re.compile(r"(?<![A-Za-z0-9_])Dune(?![A-Za-z0-9_])")

# No allowlist. The prefix is never copy, so there is no literal that legitimately says it alone.
TECHNICAL: dict[tuple[str, str], str] = {}


def literals(path: pathlib.Path) -> list[tuple[int, str]]:
    """Every string literal in a Swift file as (start line, text), comments skipped.

    Hand-written rather than regexed: `//` inside a string and `"` inside a comment both occur in
    this codebase, and either one read wrong turns a precise guard into a noisy one.
    """
    src = path.read_text(encoding="utf-8")
    i, n, line = 0, len(src), 1
    found: list[tuple[int, str]] = []
    while i < n:
        c = src[i]
        if c == "/" and src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        if c == "/" and src.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if src.startswith("/*", j):
                    depth += 1
                    j += 2
                elif src.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    line += src[j] == "\n"
                    j += 1
            i = j
            continue
        if c == "#":
            k = i
            while k < n and src[k] == "#":
                k += 1
            if k < n and src[k] == '"':
                hashes = k - i
                if src.startswith('"""', k):
                    delim, start = '"""' + "#" * hashes, k + 3
                else:
                    delim, start = '"' + "#" * hashes, k + 1
                j = start
                while j < n and not src.startswith(delim, j):
                    line += src[j] == "\n"
                    j += 1
                found.append((line, src[start:j]))
                i = j + len(delim)
                continue
            i += 1
            continue
        if c == '"':
            start_line = line
            if src.startswith('"""', i):
                j, start = i + 3, i + 3
                while j < n and not src.startswith('"""', j):
                    if src[j] == "\\":
                        j += 2
                        continue
                    line += src[j] == "\n"
                    j += 1
                found.append((start_line, src[start:j]))
                i = j + 3
                continue
            j, start = i + 1, i + 1
            while j < n:
                if src[j] == "\\":
                    j += 2
                    continue
                if src[j] == '"':
                    break
                j += 1
            found.append((start_line, src[start:j]))
            i = j + 1
            continue
        line += c == "\n"
        i += 1
    return found


def swift_sources() -> list[pathlib.Path]:
    paths: list[pathlib.Path] = []
    for base in SCAN_ROOTS:
        paths += sorted(p for p in base.rglob("*.swift") if p.is_file())
    return paths


def offenders() -> list[str]:
    found: list[str] = []
    for path in swift_sources():
        rel = path.relative_to(ROOT).as_posix()
        for line, text in literals(path):
            if not NAME.search(text):
                continue
            if (rel, text) in TECHNICAL:
                continue
            snippet = " ".join(text.split())[:70]
            found.append(f"{rel}:{line}  \"{snippet}\"")
    return found


def test_no_literal_says_the_bare_prefix() -> None:
    bad = offenders()
    assert not bad, (
        "these literals say `Dune` where the person reading them needs `Dunebot`: the prefix is for "
        "identifiers, not for copy:\n  " + "\n  ".join(bad)
    )


def test_the_scan_actually_reaches_both_apps() -> None:
    """A guard that reads nothing passes. This pins the two shells and the shared design system."""
    paths = {p.relative_to(ROOT).as_posix() for p in swift_sources()}
    assert len(paths) > 350, f"expected the whole Swift tree, walked {len(paths)} files"
    for required in (
        "Sources/DuneUI/SheetLanguage.swift",
        "Apps/DuneMac/DuneMacApp.swift",
        "Apps/DuneMobile/Views/SettingsScreen.swift",
    ):
        assert required in paths, f"{required} was not reached; the sweep is pointed at the wrong root"


def test_every_technical_exception_is_still_needed() -> None:
    """An allowlist that outlives its reason starts hiding real copy."""
    present = set()
    for path in swift_sources():
        rel = path.relative_to(ROOT).as_posix()
        present |= {(rel, text) for _, text in literals(path)}

    stale = [
        f"{rel}: {lit!r}" for rel, lit in TECHNICAL
        if (rel, lit) not in present
    ]
    assert not stale, "allowlisted literals that no longer exist — drop them:\n  " + "\n  ".join(stale)


def test_the_allowlist_gives_a_reason_for_every_entry() -> None:
    for entry, reason in TECHNICAL.items():
        assert reason and len(reason) > 20, f"{entry} needs a one-line reason"
