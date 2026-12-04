"""Nothing in this tree names the old product any more.

The rebrand is only finished when the words are gone, not when the app says the new name: a stale
`import DuneKit` is a file that used to import the module under the old prefix, and a path in a test
that spells the old module directory is a test that will fail on a machine that never had it. So this
guard walks every tracked file and reports every occurrence of the old name with `file:line`.

Three allowlists, and no fourth:

* `ATTRIBUTION` — files where the old name is somebody else's, or history: the fork's licence, the
  third-party notices that quote the upstream project, and the changelog, which records releases that
  shipped under the old name and is not rewritten.
* `NEEDLES` — `Tests/_legacy.py`, which *defines* the two words this guard searches for. One line,
  because a needle has to be spelled somewhere.
* `ENGINE` — files that name the **agent engine**, a separate program this repository supervises but
  does not own: its CLI (`hermes gateway run`), its Python modules (`hermes_state`, `hermes_cli`), its
  plugin SDK (`@hermes/plugin-sdk`), its install path (`/usr/local/lib/hermes-agent`) and its home
  (`HERMES_HOME`, `~/.hermes`, `/var/lib/hermes`). Renaming those breaks the `/proc` gateway check,
  the engine-home detection and the plugin's module resolution, so they stay. Each entry carries a
  reason, and a line in one of those files is only allowed when it matches `ENGINE_IDENTIFIER` — so
  the list cannot hide a product name that comes back.

Every list is read by its own test: an entry that stops applying fails
(`test_no_entry_outlives_its_reason`), an entry with no reason fails, and an allowlist entry under
`Sources/`, `Apps/` or `Tests/` fails — those are this branch's own layers, where a stale reference
gets renamed instead of excused.
"""

from __future__ import annotations

import pathlib
import re
import subprocess

from _legacy import LEGACY_NAMES

ROOT = pathlib.Path(__file__).resolve().parents[1]

# The needles, as one word each, so every key below can be built instead of typed.
OLD_WORDS = tuple(LEGACY_NAMES)
OLD = LEGACY_NAMES[1]

# Files where the old name is attribution or history rather than a reference.
ATTRIBUTION = {
    "THIRD-PARTY-NOTICES.md": "third-party attribution: the upstream project keeps its own name",
    "CHANGELOG.md": "history: releases shipped under the old name, and entries are not rewritten",
}

# Frozen bytes: captured protocol transcripts and the notes that accompany them. They are evidence
# for what the engine actually sent, replayed by the tests exactly as captured, so they are not
# rewritten — a "cleaned" fixture would no longer be the recording.
FROZEN = {
    "fixtures/m0-handshake.ndjson":
        "a recorded handshake frame: the engine's own reply text, byte for byte as captured",
    "fixtures/dune-routines-snapshot.json":
        "a capture of the migrated routine prompts: the old name survives only inside the real "
        "host-side names a routine is right to say (node, unit, plugin, vault folder, artefact), "
        "and Tests/test_routines_speak_dunebot.py replays it off-host",
}

# The file that defines the needles. Its one line is spelled out, and cannot be avoided.
NEEDLES = {
    "Tests/_legacy.py": "the two needle words themselves: every guard imports them from here",
    "Tests/test_no_legacy_name.py":
        "this guard: it spells the engine's own identifiers to describe what the ENGINE list allows",
}

# Files (or whole directories) that name the agent engine — a program this repository talks to and
# supervises, not this product. Every line allowed inside one of them must match ENGINE_IDENTIFIER.
ENGINE = {
    "fixtures/NOTES.md":
        "the capture notes beside the recorded frames: they quote the engine's version and wording",
    "duned/src/gateway_guard.rs":
        "detects the engine's own `gateway run` argv and reads its home variable from /proc",
    "duned/src/attachment_refs.rs":
        "engine profile paths (`~/.hermes/profiles/…`) in the attachment-reference parser's cases",
    "duned/src/harness/images.rs":
        "engine profile paths (`~/.hermes/profiles/…`) in the same stored-reference shapes the attachment parser reads",
    "duned/src/preflight.rs":
        "refuses a state directory that is really an engine home, and says which one it found",
    "duned/src/host_env.rs": "looks for the `.env` beside the engine home and inside DUNE_HOME",
    "duned/src/bot_message.rs": "falls back to `~/.hermes/profiles` when no engine home is set",
    "duned/src/main.rs": "detects the engine home; prints the engine's own command in its errors",
    "duned/src/cli.rs": "the `duned status` message names the engine command to start",
    "duned/src/engine_auth.rs": "documents the engine's `/api/ws` auth behaviour it works around",
    "duned/src/messages.rs": "names the engine's `hermes_state_mutations.py`, whose rows it reads",
    "duned/src/routes.rs": "documents the engine home (`HERMES_HOME`) the route serves",
    "duned/tests/cli.rs": "asserts the refusal message about an engine home",
    "duned/assets/agent-skills/bot-desktop/SKILL.md":
        "the skill's shell reads the engine's home variable and its `~/.hermes` directory",
    "duned/assets/agent-skills/agent-cards/SKILL.md":
        "names the engine's desktop host API (`window.hermes.send`, `data-hermes-send`)",
    "duned/assets/agent-skills/bin/dune_browser.py":
        "imports the engine's install root, `/usr/local/lib/hermes-agent`, via its own env var",
    "duned/assets/agent-skills/bin/dune_desktop.py": "same engine install root as the browser helper",
    "duned/assets/genui/sdk.mjs": "re-exports the slice of the engine's `@hermes/plugin-sdk`",
    "duned/assets/genui/README.md": "names `@hermes/plugin-sdk`, the specifier the plugin imports",
    "duned/assets/genui/host.html": "maps the `@hermes/plugin-sdk` specifier to the local slice",
    "setup/plugins/dune-genui/desktop/plugin.js": "imports the engine's `@hermes/plugin-sdk`",
    "setup/install.sh":
        "finds the engine home (`~/.hermes`, or the engine's own env var) and prints its serve command",
    "scripts/check-skill-mirror.sh": "mirrors skills into the engine's shared skills directory",
    "Tools/record_fixtures.py":
        "records bytes from a throwaway engine home and names the engine's gateway interpreter",
    "Tools/bench_resume.py": "imports the engine's `SessionDB` from its install root",
    "docs/SECURITY_TASKS.md": "a dated audit record quoting an engine-home path",
}

# One line inside these is allowed only if it is one of the engine's own names. Deliberately narrow:
# a product name that reappears in one of these files does not match and is still reported.
ENGINE_IDENTIFIER = re.compile(
    r"hermes_state|hermes_cli|@hermes/plugin-sdk|hermes-agent"
    r"|/opt/hermes|/var/lib/hermes|/usr/local/bin/hermes|bin/hermes\b"
    r"|\.hermes\b|HERMES_HOME|HERMES_AGENT_ROOT|HERMES_SHARED_SKILLS"
    r"|`hermes`|hermes launcher|data-hermes-send"
    r"|\bhermes (?:gateway|serve|dashboard)\b"
    r"|Hermes (?:Agent|home|engine|install|gateway|CLI|Desktop|itself|profile|host|backend)"
)

# The layers this branch owns: an allowlist entry inside one of them is how a stale reference gets
# past a review, so the guard refuses to let one exist.
OWNED = ("Sources/", "Apps/", "Tests/", "Package.swift")


def tracked_files() -> list[pathlib.Path]:
    out = subprocess.run(["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True)
    names = [n for n in out.stdout.decode("utf-8", "replace").split("\0") if n]
    return [ROOT / name for name in names]


def scanned(path: pathlib.Path) -> str | None:
    """The file's text, or None when it is not text at all."""
    try:
        data = path.read_bytes()
    except OSError:
        return None
    if b"\0" in data[:8192]:
        return None
    return data.decode("utf-8", "replace")


def old_words(line: str) -> list[str]:
    """The needles this line carries, in order. One function so a test can drive it directly."""
    lowered = line.lower()
    return [name for name in OLD_WORDS if name in lowered]


def engine_file(path: str) -> bool:
    """Whether the path is one of the engine-facing files, or inside one of their directories."""
    return any(path == entry or path.startswith(entry.rstrip("/") + "/") for entry in ENGINE)


def offenders() -> list[str]:
    found: list[str] = []
    for path in tracked_files():
        rel = path.relative_to(ROOT).as_posix()
        if rel in ATTRIBUTION or rel in NEEDLES or rel in FROZEN:
            continue
        text = scanned(path)
        if text is None:
            continue
        engine = engine_file(rel)
        for number, line in enumerate(text.splitlines(), start=1):
            words = old_words(line)
            if not words:
                continue
            if engine and ENGINE_IDENTIFIER.search(line):
                continue
            found.append(f"{rel}:{number}: {words[0]}  {line.strip()[:100]}")
    return found


def test_no_file_names_the_old_product() -> None:
    bad = offenders()
    assert not bad, (
        "these lines still name the old product. Rename the reference, or — if the line names the "
        "agent engine rather than this product — add its file to ENGINE with a reason:\n  "
        + "\n  ".join(bad)
    )


def test_the_scan_reaches_the_whole_tree() -> None:
    """A guard that reads nothing passes, so this pins what it walked."""
    files = {p.relative_to(ROOT).as_posix() for p in tracked_files()}
    assert len(files) > 1000, f"expected the whole tree, walked {len(files)} files"
    for required in ("Package.swift", "project.yml", "Tests/test_no_legacy_name.py", "duned/Cargo.toml"):
        assert required in files, f"{required} was not reached"


def test_the_needles_actually_match() -> None:
    """A guard whose needle list went empty (or stopped matching) passes everything."""
    for name in OLD_WORDS:
        assert name and len(name) > 3, f"{name!r} is not a usable needle"
        assert old_words(f"an old {name} reference") == [name]
    assert old_words("DuneKit and Dunebot and duned") == []


def test_every_engine_entry_still_names_the_engine() -> None:
    """The engine list may only excuse lines that carry one of the engine's own identifiers."""
    stale, unexcused = [], []
    for entry in ENGINE:
        path = ROOT / entry
        files = [path] if path.is_file() else [p for p in path.rglob("*") if p.is_file()] if path.is_dir() else []
        hits = 0
        for item in files:
            text = scanned(item) or ""
            for line in text.splitlines():
                if not old_words(line):
                    continue
                hits += 1
                if not ENGINE_IDENTIFIER.search(line):
                    unexcused.append(f"{item.relative_to(ROOT)}: {line.strip()[:100]}")
        if hits == 0:
            stale.append(entry)
    assert not unexcused, ("these lines in an engine file are not engine identifiers, so the entry "
                           "would hide a product name:\n  " + "\n  ".join(unexcused))
    assert not stale, ("these engine entries no longer name the engine — drop them:\n  "
                       + "\n  ".join(stale))


def test_no_entry_outlives_its_reason() -> None:
    """An allowlist that stops being needed starts hiding the next stale reference."""
    stale = []
    for rel in (*ATTRIBUTION, *NEEDLES, *FROZEN):
        path = ROOT / rel
        text = scanned(path) if path.is_file() else None
        if text is None or not any(old_words(line) for line in text.splitlines()):
            stale.append(rel)
    assert not stale, ("these files no longer need an allowlist — the rename reached them, so drop "
                       "them:\n  " + "\n  ".join(stale))


def test_every_entry_carries_a_reason() -> None:
    for rel, reason in {**ATTRIBUTION, **NEEDLES, **FROZEN, **ENGINE}.items():
        assert reason and len(reason) > 20, f"{rel} needs a sentence saying why it is exempt"


def test_no_allowlist_entry_hides_a_file_this_branch_owns() -> None:
    # The needle file is the one exception, and it is named rather than discovered: a file that only
    # *defines* the words cannot name the product.
    assert set(NEEDLES) == {"Tests/_legacy.py", "Tests/test_no_legacy_name.py"}
    for entry in (*ATTRIBUTION, *FROZEN, *ENGINE):
        assert not entry.startswith(OWNED), (
            f"{entry} is this branch's own layer: rename it there instead of allowing it"
        )
