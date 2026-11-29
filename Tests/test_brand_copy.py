"""The product name is Dunebot, and no user reads "Hermey" in the UI.

The fork renamed the product but not the code. Every Swift type, module, file, key, path and log
subsystem still says `Hermey` — `HermeyUI`, `HermeyTurnAttributes`, `hermey.notifications.enabled` —
and those must keep saying it: renaming them would break the wire, the stores and every install.
What must not survive is the *word the user reads*: a menu title, a button, an alert, a notification,
an About line.

So this guard reads string literals only, with a real Swift lexer, and asks one narrow question: does
a literal hold the name standing alone? `"Hermey"` yes; `"HermeyUI"`, `"HermeyMark"`,
`"Sources/HermeyUI/ToolCard.swift"` no — those are identifiers and are not this guard's business.

The allowlist is the technical exceptions: literals where the product name *is* data the program
hands to the filesystem, the log or the Metal debugger, rather than copy. Each entry names one file
and the exact literal, so a new string in an allowlisted file still fails.
"""

from __future__ import annotations

import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parent.parent
SCAN_ROOTS = [ROOT / "Sources", ROOT / "Apps"]

# The name as a word: not part of an identifier, so `HermeyUI` and `HermeyGlassBody` never match.
NAME = re.compile(r"(?<![A-Za-z0-9_])Hermey(?![A-Za-z0-9_])")

# (file, literal) -> why the user never reads this as the product's name. Only literals the scan
# would otherwise flag belong here: identifiers, asset names and repo paths never reach it.
TECHNICAL = {
    ("Sources/HermesKit/CacheStore.swift", "Hermey"):
        "Application Support directory name; renaming it orphans every existing install's cache",
    ("Sources/HermesKit/ClientLog.swift", "Hermey"):
        "log directory on disk, beside `/var/log/hermey` on the host",
    ("Sources/HermesKit/PetConversationStore.swift", "Hermey"):
        "Application Support directory name for stored conversations",
    ("Apps/HermesMac/Pairing/PairingStore.swift", "Hermey"):
        "Application Support directory name for the pairing record",
    ("Apps/HermesMac/LocalComputer/ComputerFiles.swift", "Hermey"):
        "the workspace directory itself, created and read by path",
    ("Apps/HermesMac/LocalComputer/ComputerFiles.swift",
     "Library/Application Support/Hermey/Computer/Workspace"):
        "fallback path used when Application Support cannot be resolved",
    ("Sources/HermeyUI/ClientLogView.swift",
     "Hermey 0.1.442 (build 442)\\niOS 18.2 · host: casa · direct"):
        "DEBUG-only #Preview fixture standing in for a real log header",
    ("Apps/HermesMac/Support/LaunchAtLogin.swift", "Hermey: login item %@ failed: %@"):
        "NSLog line in the system log",
    ("Apps/HermesMobile/Views/LiveActivityCoordinator.swift",
     "no card: Live Activities are turned off for Hermey in Settings"):
        "ClientLog diagnostic line (category `live-activity`), not UI",
}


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


def test_no_user_facing_literal_says_hermey() -> None:
    bad = offenders()
    assert not bad, (
        "these string literals still name the product Hermey — change the word to Dunebot, or add "
        "the literal to TECHNICAL with the reason a user never reads it:\n  " + "\n  ".join(bad)
    )


def test_the_scan_actually_reaches_both_apps() -> None:
    """A guard that reads nothing passes. This pins the two shells and the shared design system."""
    paths = {p.relative_to(ROOT).as_posix() for p in swift_sources()}
    assert len(paths) > 350, f"expected the whole Swift tree, walked {len(paths)} files"
    for required in (
        "Sources/HermeyUI/SheetLanguage.swift",
        "Apps/HermesMac/HermesMacApp.swift",
        "Apps/HermesMobile/Views/SettingsScreen.swift",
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
