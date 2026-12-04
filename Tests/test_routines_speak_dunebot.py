"""Every routine speaks Dunebot: no prompt describes the platform as the old name, and no prompt
sends a bot to a path that only ever existed in the old install.

Why this file exists. The routines running on this host were migrated from the other install, and
the migration carried each prompt across verbatim — it did not rewrite it. So a routine still told
its bot to run a digest script under `/root/.<old>/profiles/crony/scripts/…` against `state.db`, to
read a runbook in `/root/homelab-memory`, and to report "what <old> carried out". In a Dunebot
container none of those paths exist and the platform is not the old one, so the job failed on its
first line, or reported on a product that was not running it.

Three rules, and what each one protects:

**1. No prompt names the other platform.** "… sessions", "what … carried out" became "Dunebot".
This is a *word* rule, and a word is only safe to forbid when its exceptions are enumerated — so
every real, host-side name that is still true outside the container (the node called by the old
name, its systemd unit, the compression plugin, the vault folder, the `…-state` backup artefact,
the literal email subject) is allowlisted below **with a one-line reason**, and a hit no pattern
covers fails with its surrounding text.

**2. No prompt points at an old-only path.** `<home>/profiles/<bot>/scripts/x.py` became
`/data/bots/<bot>/scripts/x.py`; `/root/homelab-memory` became the bot's own
`memories/homelab-memory/`. Those are unambiguous and need no allowlist — except the host-side
backup directory `/root/.<old>/backups`, which is a real thing a report must name.

**3. The two routines that audit the *other* repository are parked, not ported.** They maintain the
other product itself; rewriting their text would be nonsense, so they stay word-for-word and
disabled. This test pins both halves: never rewritten, never left enabled.

Sources, in order: `$DUNE_ROUTINES_FILE`, the live `/data/routines.json`, and the capture at
`fixtures/dune-routines-snapshot.json`. Every source that exists is checked, so a live host and an
off-host checkout are both covered.

The needles are imported, never typed: `Tests/_legacy.py` defines them once, and
`test_no_legacy_name.py` refuses to let this file spell them.
"""

from __future__ import annotations

import json
import os
import re
import unittest
from pathlib import Path

from _legacy import LEGACY_NAMES

ROOT = Path(__file__).resolve().parents[1]
LIVE = Path("/data/routines.json")
CAPTURE = ROOT / "fixtures" / "dune-routines-snapshot.json"

# The platform name the rename removes, and the repository name of the other product. Spelled once,
# in `_legacy.py`; every pattern below is built from these so this file carries no literal.
NAME = LEGACY_NAMES[0]
OTHER = LEGACY_NAMES[1]
N = re.escape(NAME)

# Routines that maintain the other product itself. Owner's decision: leave their text exactly as it
# is and keep them disabled, so they stop failing. Pinned by id, not by name, so a rename cannot
# quietly take them out of this guard.
PARKED_IDS = {
    "fbc2fb0f324d": f"{OTHER}-nightly-audit: audits the other product's repository, not this one",
    "9326c5a828f8": "Compression Plugin Weekly Brainstorm: maintains the other product's compression plugin",
}

# Real names on the host, outside the container, that a routine is right to say. Each entry is
# (pattern, one-line reason). A hit no pattern covers is a failure — adding one is a deliberate act
# with a written justification beside it.
ALLOWED_NAMES = [
    (rf"{N}\.corvus-vibes\.ts\.net",
     "tailnet DNS name of the node still called by the old name; renaming it breaks MagicDNS"),
    (rf"{N}-native-gateway\.service",
     "systemd unit that runs the other product's gateway on CT101; a real service name"),
    (rf"{N}_dashboard",
     "host-side dashboard service a report may watch; a real service name"),
    (rf"{N}-tool-compress",
     "the other product's plugin directory; that is what the plugin is called"),
    (f"Homelab & Self-hosting/{NAME.capitalize()}",
     "folder name inside the OMV Obsidian vault; renaming it breaks the path"),
    (rf"{N}-state",
     "backup artefact name written by the host's state backup; renaming breaks the copy job"),
    (rf"/root/\.{N}/backups/",
     "host-side backup directory of the other product; a report must name it as it is"),
    (rf"casa, cloudhome, {N},|Scope: {N},|disabled on {N} and|Active nodes: {N},|warning on {N} is cosmetic",
     "the node inventory on CT101 really contains a node called by the old name"),
    (rf"- {N}: \*\*CT101|\*\*{N} \(CT101\)",
     "that same node, named in the maintenance routine's node table"),
    (rf"{NAME.capitalize()} Daily Brief",
     "literal subject line produced by the daily-brief email script"),
    (rf"{NAME.capitalize()} agent state backup to OMV",
     "routine name for the host-side backup of the other product's state; it describes the artefact "
     "it copies, so it stays"),
]

# Paths that belong to the other install's home and cannot exist in a Dunebot container. Matching one
# is always a defect: the routine would shell a path that is not there.
FORBIDDEN_PATHS = [
    f"/root/.{NAME}/profiles",
    f"/root/.{NAME}/.env",
    f"~/.{NAME}",
    f"/opt/{NAME}-task-journal",
    "/root/homelab-memory",
    f"/etc/{NAME}",
    "state.db",
]

ALLOWED = [(re.compile(p, re.I), why) for p, why in ALLOWED_NAMES]
NEEDLE = re.compile(N, re.I)


def sources() -> list[tuple[str, list[dict]]]:
    found: list[tuple[str, list[dict]]] = []
    explicit = os.environ.get("DUNE_ROUTINES_FILE")
    for label, path in (("$DUNE_ROUTINES_FILE", explicit), ("/data/routines.json", LIVE),
                        ("capture", CAPTURE)):
        if not path:
            continue
        p = Path(path)
        if not p.is_file():
            continue
        doc = json.loads(p.read_text())
        found.append((f"{label} ({p})", doc.get("routines", [])))
    return found


def uncovered(text: str) -> list[tuple[int, str]]:
    """Every needle not inside an allowlisted span, with 60 chars of context."""
    spans = [m.span() for rx, _ in ALLOWED for m in rx.finditer(text)]
    bad = []
    for m in NEEDLE.finditer(text):
        if not any(a <= m.start() and m.end() <= b for a, b in spans):
            bad.append((m.start(), text[max(0, m.start() - 60):m.end() + 60].replace("\n", " ")))
    return bad


class RoutinesSpeakDunebot(unittest.TestCase):
    def setUp(self):
        self.srcs = sources()
        if not self.srcs:
            self.skipTest("no routines.json and no capture to read")

    def test_no_routine_calls_the_platform_by_the_old_name(self):
        problems = []
        for label, routines in self.srcs:
            for r in routines:
                if r.get("id") in PARKED_IDS:
                    continue  # rule 3: text deliberately untouched
                blob = f"{r.get('name', '')}\n{r.get('prompt', '')}"
                for _, ctx in uncovered(blob):
                    problems.append(f"{label}: [{r.get('name')}] …{ctx}…")
        self.assertEqual(
            [], problems,
            "a routine still names the platform by the old name (or names an old-name thing that is "
            "not in ALLOWED_NAMES with a reason):\n  " + "\n  ".join(sorted(set(problems))),
        )

    def test_no_routine_shells_an_old_only_path(self):
        problems = []
        for label, routines in self.srcs:
            for r in routines:
                if r.get("id") in PARKED_IDS:
                    continue
                blob = f"{r.get('name', '')}\n{r.get('prompt', '')}"
                for bad in FORBIDDEN_PATHS:
                    if bad in blob:
                        problems.append(f"{label}: [{r.get('name')}] names {bad}")
        self.assertEqual([], problems, "a routine points at an old-only path:\n  " + "\n  ".join(problems))

    def test_parked_routines_stay_disabled_and_unrewritten(self):
        """The two other-product routines are never ported into nonsense, and never run."""
        seen = set()
        for label, routines in self.srcs:
            by_id = {r.get("id"): r for r in routines}
            for rid, why in PARKED_IDS.items():
                r = by_id.get(rid)
                if r is None:
                    continue
                seen.add(rid)
                self.assertFalse(
                    r.get("enabled"), f"{label}: [{r.get('name')}] must stay disabled — {why}"
                )
                self.assertNotIn(
                    "Dunebot", r.get("prompt") or "",
                    f"{label}: [{r.get('name')}] was rewritten; its text must stay untouched",
                )
        self.assertTrue(seen, "none of the parked routines were found — check PARKED_IDS")

    def test_every_script_a_routine_shells_is_under_the_bots_own_home(self):
        """`/data/bots/<bot>/…` — nothing outside /data, for the scripts the port moved."""
        problems = []
        for label, routines in self.srcs:
            for r in routines:
                if r.get("id") in PARKED_IDS:
                    continue
                for m in re.finditer(r"(?:python3|bash|sh)\s+(/\S+\.(?:py|sh))", r.get("prompt") or ""):
                    if not m.group(1).startswith("/data/"):
                        problems.append(f"{label}: [{r.get('name')}] runs {m.group(1)}")
        self.assertEqual([], problems, "a routine runs a script outside /data:\n  " + "\n  ".join(problems))


if __name__ == "__main__":
    unittest.main()
