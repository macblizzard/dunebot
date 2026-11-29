"""The backend is Rust, and this is the test that keeps it that way.

`docs/RUST-FIRST.md` states the rule, lists every non-Rust thing on the runtime path with a verdict,
and orders the work that removes them. A document like that rots in three specific ways, and this
file fails on each of them:

* **A new interpreter file appears on the runtime path.** A helper script is the easy thing to add
  and the expensive thing to keep: it puts an interpreter in the image and an execution path in
  front of a model. Anything outside `duned/` that Python, Node, Go, a JVM or a Ruby would have to
  run must be on [`ALLOWLIST`] — one line, with the reason it is not in the container.
* **The rule is edited into a suggestion.** The rule is one quotable sentence; a policy whose rule
  can be softened in a later commit is not a policy. It is pinned here.
* **The inventory drifts from the tree.** Every row must keep a verdict, every row that names a
  repository path must name one that still exists, and every interpreter file *inside* `duned/` must
  appear as a row — so a new bundled script fails the suite until it is documented and judged. The
  `Counts:` line is compared with the table, because a total nobody checks is a total that lies.

The allowlist is checked from both sides: an entry that matches no tracked file fails, so it cannot
survive as an excuse for a file that was already deleted or ported.

What this cannot see, and therefore what still needs a reviewer:

* Anything outside this repository — the engine process, a harness CLI, an interpreter baked into a
  base image. The document says so where it lists them (`—` in the Path column).
* Whether an allowlisted file is *still* build-time only. The entry records why it qualified; if
  `setup/install.sh` starts installing it, nothing here notices.
* Code inside a string — a script embedded with `include_bytes!`, a command built from a
  configuration value.
"""

from __future__ import annotations

import pathlib
import re
import subprocess
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
DOC = ROOT / "docs" / "RUST-FIRST.md"

# The rule, as one sentence. Not a paraphrase: this exact string is what the document must carry.
RULE = "No interpreter runs inside the Dunebot container."

INVENTORY_HEADER = ("Path", "What it is", "Runs in", "Verdict", "Why")

VERDICTS = ("PORT_TO_RUST", "KEEP_RUNTIME", "KEEP_BUILD_ONLY", "DELETE")

#: File suffixes that mean "something has to interpret this before it runs".
#: Ruby, Perl and PHP are here for the same reason as Python: the rule is about interpreters, not
#: about one language, and a shell or Swift file is not on this list because neither needs an
#: interpreter in the image.
CODE_SUFFIXES = (
    ".py", ".pyw",
    ".js", ".mjs", ".cjs", ".ts",
    ".go", ".java", ".kt", ".kts", ".scala", ".jar",
    ".rb", ".pl", ".php", ".cs", ".lua",
)

#: Everything this guard refuses, with the reason it is allowed to stay. One line per entry, and the
#: glob must match at least one tracked file (`test_the_allowlist_has_no_dead_entries`).
#:
#: A directory glob is deliberate for the two vendored trees: 108 noVNC files are not 108 decisions,
#: they are one decision ("third-party viewer code inside the app bundle"), and a per-file list would
#: be an invitation to add a 109th without reading the reason.
ALLOWLIST = (
    (
        "Tests/**",
        "the Python suite: build/test host only, never installed by setup/install.sh, never named "
        "by a shipped skill",
    ),
    (
        "Tools/**",
        "release, CI, docs-site and operator tooling: runs on a build or release machine, never in "
        "the container",
    ),
    (
        "scripts/smoke-relay.py",
        "operator smoke test that needs the third-party `websockets` package and a live engine; run "
        "by hand from docs/QA.md",
    ),
    (
        "Apps/DuneMac/Resources/novnc/**",
        "vendored noVNC, executed by the app's WKWebView on the Mac — the client is the browser",
    ),
    (
        "Apps/DuneMobile/Resources/novnc/**",
        "the same vendored noVNC for iOS, executed by the app's WKWebView",
    ),
    (
        "browser-extension/**",
        "loaded into the bot's Chromium as an unpacked extension; JavaScript is the language of the "
        "thing being driven, and the extension is a client of a Rust route",
    ),
    (
        "setup/plugins/dune-genui/desktop/plugin.js",
        "the card plugin bundle the app's WebView imports at draw time, kept live so a plugin update "
        "needs no app rebuild",
    ),
    (
        "docs/**",
        "documentation: prose and code samples, nothing here is installed or executed",
    ),
    (
        "fixtures/**",
        "captured protocol transcripts replayed by the tests, byte for byte as recorded",
    ),
    (
        ".github/**",
        "CI and release workflows: GitHub runners only",
    ),
)


def tracked() -> list[str]:
    """Every tracked path, POSIX separators. `git ls-files` so an untracked scratch file is ignored."""
    out = subprocess.run(
        ["git", "ls-files", "-z"], cwd=ROOT, capture_output=True, check=True
    )
    return [name for name in out.stdout.decode("utf-8", "replace").split("\0") if name]


def is_code(path: str) -> bool:
    return path.lower().endswith(CODE_SUFFIXES)


def matches(pattern: str, path: str) -> bool:
    """A glob of ours: `dir/**` is the directory and everything under it, anything else is exact.

    Deliberately not `fnmatch`: `Tests/**` must not match `TestsX/foo.py`, and an exact entry must
    not quietly become a prefix match.
    """
    if pattern.endswith("/**"):
        prefix = pattern[: -len("/**")]
        return path == prefix or path.startswith(prefix + "/")
    return path == pattern


def allowlisted(path: str) -> bool:
    return any(matches(pattern, path) for pattern, _ in ALLOWLIST)


def document() -> str:
    if not DOC.exists():
        raise AssertionError(
            "docs/RUST-FIRST.md is gone. The Rust-first policy is the document; restore it rather "
            "than deleting the test that reads it."
        )
    return DOC.read_text(encoding="utf-8")


def inventory_rows(text: str) -> list[tuple[int, list[str]]]:
    """(line number, cells) for every row of the inventory table, separator excluded.

    Only the table under the inventory header is read: the document has several tables and the
    backlog's columns are not these.
    """
    lines = text.splitlines()
    start = None
    for index, line in enumerate(lines):
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if tuple(cells) == INVENTORY_HEADER:
            start = index + 1
            break
    if start is None:
        raise AssertionError(
            "the inventory table is missing: no line is exactly `" + " | ".join(INVENTORY_HEADER)
            + "`. The table's columns are what makes it checkable."
        )

    rows: list[tuple[int, list[str]]] = []
    for index in range(start, len(lines)):
        line = lines[index]
        if not line.startswith("|"):
            break
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if all(set(cell) <= {"-", ":"} and cell for cell in cells):
            continue  # the |---|---| separator
        rows.append((index + 1, cells))
    if not rows:
        raise AssertionError("the inventory table has a header and no rows")
    return rows


def bare(cell: str) -> str:
    """A path cell without its backticks."""
    return cell.strip().strip("`").strip()


class NoInterpreterOnTheRuntimePath(unittest.TestCase):
    """The rule itself, checked against the tree rather than against the document."""

    def test_no_file_outside_duned_needs_an_interpreter(self) -> None:
        offenders = [
            path
            for path in tracked()
            if is_code(path) and not path.startswith("duned/") and not allowlisted(path)
        ]
        self.assertEqual(
            offenders,
            [],
            "these files need an interpreter and are neither in duned/ nor on the allowlist:\n  "
            + "\n  ".join(offenders)
            + "\n\nEither port the capability into duned/ (see docs/RUST-FIRST.md, "
            "\"How to add a capability\"), or add ONE allowlist line here with the reason it never "
            "runs in the container. Do not widen an existing glob to cover it.",
        )

    def test_the_allowlist_has_no_dead_entries(self) -> None:
        paths = tracked()
        dead = [pattern for pattern, _ in ALLOWLIST if not any(matches(pattern, p) for p in paths)]
        self.assertEqual(
            dead,
            [],
            "allowlist entries that match no tracked file — the file was deleted or ported, so the "
            "excuse must go with it: " + ", ".join(dead),
        )

    def test_every_allowlist_entry_explains_itself(self) -> None:
        hollow = [pattern for pattern, reason in ALLOWLIST if len(reason.split()) < 6]
        self.assertEqual(hollow, [], "these allowlist entries carry no real reason: " + ", ".join(hollow))


class ThePolicyStatesItsRule(unittest.TestCase):
    def test_the_rule_is_stated(self) -> None:
        text = document()
        self.assertIn(
            RULE,
            text,
            "docs/RUST-FIRST.md no longer states the rule as `" + RULE + "`. The rule is pinned "
            "verbatim because a policy that can be softened in passing is not a policy.",
        )
        self.assertIn("## The rule", text, "the rule lost its section heading")
        self.assertIn("## What may break the rule", text, "the exceptions section is gone")

    def test_the_inventory_table_is_present(self) -> None:
        inventory_rows(document())  # raises with a message naming the header it wanted

    def test_the_recipe_survives(self) -> None:
        text = document()
        self.assertIn("## How to add a capability", text, "the recipe for adding a capability is gone")
        self.assertIn(
            "mcp_host.rs",
            text,
            "the recipe must say where a harness-reachable capability is exposed",
        )


class TheInventoryIsComplete(unittest.TestCase):
    def test_every_row_has_a_verdict(self) -> None:
        bad: list[str] = []
        for number, cells in inventory_rows(document()):
            if len(cells) != len(INVENTORY_HEADER):
                bad.append(f"line {number}: {len(cells)} columns, expected {len(INVENTORY_HEADER)}")
            elif cells[3] not in VERDICTS:
                bad.append(f"line {number}: verdict {cells[3]!r} is not one of {', '.join(VERDICTS)}")
        self.assertEqual(bad, [], "inventory rows without a real verdict:\n  " + "\n  ".join(bad))

    def test_every_row_names_something_that_exists(self) -> None:
        missing: list[str] = []
        for number, cells in inventory_rows(document()):
            path = bare(cells[0])
            if path in ("", "—", "-"):
                continue  # out of tree: the document says so, and a reviewer has to
            target = ROOT / path.rstrip("/")
            if not target.exists():
                missing.append(f"line {number}: {path}")
        self.assertEqual(
            missing,
            [],
            "the inventory names files or directories that are not in the tree:\n  "
            + "\n  ".join(missing)
            + "\n\nIf it was ported or deleted, update the row; that is the whole point of the table.",
        )

    def test_every_interpreter_file_inside_duned_is_in_the_inventory(self) -> None:
        documented = {bare(cells[0]) for _, cells in inventory_rows(document())}
        # `duned/tests/` is the harness's own fixture tree: a fake ACP agent has to be a program, and
        # it is covered by one row for the directory rather than one per fixture.
        undocumented = [
            path
            for path in tracked()
            if path.startswith("duned/")
            and is_code(path)
            and path not in documented
            and not path.startswith("duned/tests/")
        ]
        self.assertEqual(
            undocumented,
            [],
            "these interpreter files ship inside duned/ and have no inventory row:\n  "
            + "\n  ".join(undocumented)
            + "\n\nEvery non-Rust file under duned/ is a porting decision; docs/RUST-FIRST.md is "
            "where the decision is recorded.",
        )

    def test_the_counts_line_matches_the_table(self) -> None:
        text = document()
        counts: dict[str, int] = {}
        for _, cells in inventory_rows(text):
            counts[cells[3]] = counts.get(cells[3], 0) + 1

        line = next((l for l in text.splitlines() if l.startswith("Counts:")), None)
        self.assertIsNotNone(line, "the inventory lost its `Counts:` line")
        claimed = {
            verdict: int(number)
            for number, verdict in re.findall(r"(\d+)\s+(" + "|".join(VERDICTS) + r")", line)
        }
        self.assertEqual(
            claimed,
            counts,
            "the `Counts:` line disagrees with the table (" + line.strip() + "). Update the line: a "
            "total nobody checks is a total that lies.",
        )
        total = re.search(r"\((\d+) rows\)", line)
        self.assertIsNotNone(total, "the counts line should say how many rows there are, e.g. `(27 rows)`")
        self.assertEqual(int(total.group(1)), len(inventory_rows(text)))


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
