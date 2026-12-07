"""Every capability a new install must have arrives as a bundled skill.

Standing decision, 2026-11-19: a feature that a bot cannot discover does not exist for the user. When
a host needs a bot to know something for a Dunebot app feature to work — the Mac bridge, the desktop a
bot draws on — the instruction ships **inside the host service** and is rendered on every start, so
a fresh install has it without anybody copying files.

The Python bridge used to own this. Since the bridge was removed, the templates live in
`duned/assets/agent-skills/` and are embedded into the binary by `duned/src/skills.rs`; the
installer half is covered by that module's own Rust tests (`cargo test` in `duned/`).

This file pins the mechanism rather than one skill's wording:

* every directory under `agent-skills/` is a skill, and every one of them is embedded;
* each template is loadable by Dunebot (frontmatter first line, name matching its directory, a
  description the index can print) and marked as ours so a template update may replace it;
* the desktop skill stays about the host's screen, never the owner's Mac.
"""

import pathlib
import re
import unittest

from _daemon import DAEMON

ROOT = pathlib.Path(__file__).resolve().parents[1]
BUNDLE = DAEMON / "assets" / "agent-skills"
SKILLS_RS = (DAEMON / "src" / "skills.rs").read_text(encoding="utf-8")


class TheBundleIsComplete(unittest.TestCase):
    def test_bot_computer_ships_with_the_host(self) -> None:
        self.assertTrue((BUNDLE / "bot-computer" / "SKILL.md").is_file())

    def test_the_mac_skill_is_still_there(self) -> None:
        self.assertTrue((BUNDLE / "mac-local-computer" / "SKILL.md").is_file())

    def test_every_bundled_directory_is_declared(self) -> None:
        """A skill nobody embeds is a file, not a feature.

        Retargeted from `dune_bridge/agent_skills.py::BUNDLED_SKILLS` (deleted with the Python
        bridge): the declaration is now the `include_str!` beside each skill's name.
        """
        on_disk = {p.parent.name for p in BUNDLE.glob("*/SKILL.md")}
        for name in on_disk:
            self.assertIn(f'../assets/agent-skills/{name}/SKILL.md', SKILLS_RS,
                          f"{name} is on disk but skills.rs never embeds it")

    def test_the_embedded_bundle_is_the_one_in_the_tree(self) -> None:
        """The old `package_data` test, in Rust terms: `include_str!` is the packaging."""
        self.assertIn('include_bytes!("../assets/agent-skills/bin/local_computer.py")', SKILLS_RS)


class EveryTemplateIsLoadable(unittest.TestCase):
    def test_frontmatter_and_name_match_the_directory(self) -> None:
        for skill in sorted(BUNDLE.glob("*/SKILL.md")):
            with self.subTest(skill=skill.parent.name):
                text = skill.read_text(encoding="utf-8")
                self.assertTrue(text.startswith("---\n"), "Dunebot reads frontmatter from line one")
                self.assertIn(f"name: {skill.parent.name}", text)

    def test_the_description_fits_the_index(self) -> None:
        for skill in sorted(BUNDLE.glob("*/SKILL.md")):
            with self.subTest(skill=skill.parent.name):
                text = skill.read_text(encoding="utf-8")
                line = next(l for l in text.splitlines() if l.startswith("description:"))
                description = line.split(":", 1)[1].strip().strip('"')
                self.assertLessEqual(len(description), 60, description)

    def test_ours_to_update(self) -> None:
        """Without the marker an update is refused as `foreign` and users keep old instructions."""
        # Read from the daemon, not repeated here: the marker the host writes and the marker the
        # skills carry have to be one string, and a second copy is how they drift.
        marker = re.search(r'MANAGED_MARKER: &str = "([^"]+)"', SKILLS_RS)
        self.assertIsNotNone(marker, "skills.rs no longer defines MANAGED_MARKER")
        for skill in sorted(BUNDLE.glob("*/SKILL.md")):
            with self.subTest(skill=skill.parent.name):
                self.assertIn(marker.group(1), skill.read_text(encoding="utf-8"))


class TheDesktopSkillSaysTheThingsThatWentWrong(unittest.TestCase):
    """Written from two real failures: a bot used the owner's own display and reported success.

    The skill is route-based now — there is no display file to read and no shared screen to borrow:
    the bot's own screen is the host's, reached at `/v1/bots/{bot}/…`.
    """

    def setUp(self) -> None:
        self.text = (BUNDLE / "bot-computer" / "SKILL.md").read_text(encoding="utf-8")

    def test_it_names_the_bots_own_screen(self) -> None:
        self.assertIn("screen of your own", self.text)

    def test_it_drives_the_browser_through_the_routes(self) -> None:
        self.assertIn("/v1/bots/{bot}/browser/navigate", self.text)
        self.assertIn("not through a shell command", self.text)

    def test_it_needs_the_hosts_bearer(self) -> None:
        self.assertIn("@@TOKEN_FILE@@", self.text)
        self.assertIn("@@API@@", self.text)


if __name__ == "__main__":
    unittest.main()


class TheyAreSeparateCapabilities(unittest.TestCase):
    """Owner, 2026-11-19: "computer use / local Mac access and bot desktop are different skills".

    One is about the owner's Mac, reachable through the host service with a CLI per command; the
    other is about the host's own screen, which exists whether or not a Mac is ever paired. Bundling
    them together would be a mistake in either direction: a host with no Mac still needs a desktop,
    and a desktop instruction is useless where a bot needs to run `xcodebuild`.

    The installer half ("a CLI failure still installs the desktop skill", `needs_cli`) moved to
    `duned/src/skills.rs`, which has its own tests — `without_the_cli_only_the_skill_that_needs_it`
    `_is_held_back` and `scripts_land_executable_beside_the_cli_and_render_their_path`.
    """

    def test_the_desktop_skill_does_not_talk_about_the_mac(self) -> None:
        text = (BUNDLE / "bot-computer" / "SKILL.md").read_text(encoding="utf-8").lower()
        for term in ("macbook", "local_computer", "xcode", "dunebot app"):
            self.assertNotIn(term, text, f"the desktop skill is not the Mac skill: {term}")


SHARED = pathlib.Path("/root/.dunebot/shared/skills")


def present(path: pathlib.Path) -> bool:
    """Whether the path is on this machine and readable by this process.

    An unreadable `/root` raises `EACCES` from `stat`, which `exists()`/`is_file()` do not swallow;
    for a mirror check, "cannot see it" means the same as "not installed here".
    """
    try:
        return path.is_file()
    except OSError:
        return False


class TheCardsPolicyIsOneText(unittest.TestCase):
    """Owner, 2026-11-25: "all bots always use cards wherever possible… make sure that our duned
    installation should cover all of these by default."

    The policy is written once, in the fleet's shared skills, and mirrored into the bundle so a fresh
    host has it with nobody copying files. Two copies that can differ are two policies: this pins the
    mirror, and `scripts/check-skill-mirror.sh` is the same check for a host without pytest.

    Skipped on CI, where `/root/.dunebot/shared/skills` does not exist — the bundle is still pinned to
    carry the rule by name, below.
    """

    CARD_RULE = "## Cards first — the standing rule"

    @unittest.skipUnless(present(SHARED / "agent-cards" / "SKILL.md"), "no shared skills library here")
    def test_the_bundle_is_the_shared_copy(self) -> None:
        canon = (SHARED / "agent-cards" / "SKILL.md").read_text(encoding="utf-8")
        bundle = (BUNDLE / "agent-cards" / "SKILL.md").read_text(encoding="utf-8")
        self.assertEqual(
            canon, bundle,
            "agent-cards drifted from /root/.dunebot/shared/skills — edit the canon and run "
            "scripts/check-skill-mirror.sh --fix, never the bundle alone",
        )

    def test_the_rule_survives_a_build_without_the_fleet(self) -> None:
        text = (BUNDLE / "agent-cards" / "SKILL.md").read_text(encoding="utf-8")
        self.assertIn(self.CARD_RULE, text)
        for name in ("R1 — A multiple-choice question is a card", "R2 — An approval is a card",
                     "R3 — Plain text only where nothing can draw", "R4 — Secrets never come through chat"):
            self.assertIn(name, text, f"the cards-first rule lost {name}")

    def test_it_names_the_secure_entry_requirement(self) -> None:
        text = (BUNDLE / "agent-cards" / "SKILL.md").read_text(encoding="utf-8")
        self.assertIn("SECURE-ENTRY", text)
        # The exact call lives in `signin`; this file must point there or the rule and the schema drift.
        self.assertIn("`signin` skill", text)

    def test_it_never_promises_a_kind_the_renderer_cannot_read(self) -> None:
        """A `secure-entry` kind written into a card file today draws "Card not available"."""
        text = (BUNDLE / "agent-cards" / "SKILL.md").read_text(encoding="utf-8")
        self.assertIn('"kind": "secure-entry"', text)  # named, in the do-not-write warning
        self.assertNotIn('"kind": "secure-entry",\n  "title"', text)  # never as an example to copy

    def test_it_says_how_a_bot_knows_where_it_is(self) -> None:
        text = (BUNDLE / "agent-cards" / "SKILL.md").read_text(encoding="utf-8")
        self.assertIn("## Which chat am I in?", text)
        self.assertIn("`Platform:`", text)
        for surface in ("telegram", "slack", "tui", "cron", "subagent", "bot_chat"):
            self.assertIn(surface, text, f"the surface table does not name {surface}")

    def test_the_fleet_prompt_carries_it_too(self) -> None:
        """The host's prompt block is the other half: a skill is only read on demand.

        One source as of 2026-12-08: `duned/src/prompt/fleet.rs`, injected into every turn. The
        older per-profile `fleet-base.md` is read only when a checkout still carries one.
        """
        fleet = pathlib.Path("/root/jobs/dunebot/deploy/soul/fleet-base.md")
        if present(fleet):
            text = fleet.read_text(encoding="utf-8")
            self.assertIn("**Cards first — every bot, every turn.**", text)
            self.assertIn("agent-cards", text)
            return
        text = (DAEMON / "src" / "prompt" / "fleet.rs").read_text(encoding="utf-8")
        self.assertIn("**Cards first, every bot, every turn.**", text)
        self.assertIn("agent-cards", text)
        self.assertIn("never prose or a list", text)
