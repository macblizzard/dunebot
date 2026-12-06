"""The bot's computer: a desktop, and a Chromium a bot can drive — pinned from the outside.

`docs/BOT-COMPUTER.md` describes what this is. These assertions are the properties whose absence has
a specific failure, and every one of them has been that failure at least once elsewhere in this repo:

* **A route with no device credential.** `/v1/bots/{bot}/browser/*` drives a browser holding the
  owner's sessions; a route that forgot `require_device` is the whole of "any local process can read
  an authenticated page". Checked by reading each handler's body, not by trusting the router.
* **A debugging port on something other than loopback.** CDP has no authentication at all: the bind is
  the entire access control. `--remote-debugging-address=127.0.0.1`, no `EXPOSE`, nothing published.
* **An interpreter in the image.** The rule is `docs/RUST-FIRST.md`'s, and `test_rust_first.py`
  enforces it for the tree while `test_container_assets.py` enforces it for the images; this file
  catches the specific way the browser work could break it — a Node driver or a Python helper next to
  the CDP client.
* **A wallpaper that is fetched.** A runtime fetching a wallpaper shows a grey rectangle on a host
  with no network, which is the bug this work fixes. The image must be bytes in the binary.
* **A skill nobody can see.** A capability the bot cannot read about does not exist: the bundled skill
  has to be in `BUNDLED_SKILLS` and land in the directory `/v1/bots/{bot}/skills` reads.
* **A fill that could leak.** The route takes a vault *name*; the value must travel from the store to
  `Input.insertText` and nowhere else.

Run with the rest of the suite: `python3 -m pytest Tests/test_bot_desktop_and_browser.py -q`.
"""

from __future__ import annotations

import re
import struct
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DUNED = ROOT / "duned" / "src"
ASSETS = ROOT / "duned" / "assets"
FULLFILE = ROOT / "deploy" / "docker" / "Dockerfile.full"
SLIMFILE = ROOT / "deploy" / "docker" / "Dockerfile"
COMPOSE = ROOT / "deploy" / "docker" / "compose.yaml"
DOC = ROOT / "docs" / "BOT-COMPUTER.md"
MATRIX = ROOT / "docs" / "FEATURE_MATRIX.md"

SKILL = "bot-computer"

BROWSER_ROUTES = {
    ("GET", "/v1/bots/{profile}/browser"): "status",
    ("GET", "/v1/bots/{profile}/browser/tabs"): "tab_list",
    ("POST", "/v1/bots/{profile}/browser/navigate"): "navigate_route",
    ("POST", "/v1/bots/{profile}/browser/screenshot"): "screenshot_route",
    ("POST", "/v1/bots/{profile}/browser/click"): "click_route",
    ("POST", "/v1/bots/{profile}/browser/type"): "type_route",
    ("POST", "/v1/bots/{profile}/browser/keys"): "keys_route",
    ("POST", "/v1/bots/{profile}/browser/eval"): "eval_route",
    ("POST", "/v1/bots/{profile}/browser/fill"): "fill_route",
    ("GET", "/v1/bots/{profile}/desktop/windows"): "windows_route",
    ("POST", "/v1/bots/{profile}/desktop/launch"): "launch_route",
    ("POST", "/v1/bots/{profile}/desktop/focus"): "focus_route",
}


def read(path: Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def source(name: str) -> str:
    return read(DUNED / name)


def fn_body(text: str, name: str) -> str:
    """The body of `async fn name(…) { … }` / `fn name(…) { … }`, by brace matching.

    A regex up to the next `\n}` would stop at a nested block; the browser handlers all have them.
    """
    match = re.search(rf"\bfn {re.escape(name)}\s*\(", text)
    assert match, f"`fn {name}` is gone"
    start = text.index("{", match.end())
    depth = 0
    for index in range(start, len(text)):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return text[start : index + 1]
    raise AssertionError(f"`fn {name}` never closes")


def apk_add_command(dockerfile: str) -> str:
    r"""One `RUN apk add …` as text, with its `\`-continued lines joined."""
    lines = dockerfile.splitlines()
    found = []
    for index, line in enumerate(lines):
        if line.strip().startswith("RUN apk add"):
            command = []
            for follow in lines[index:]:
                command.append(follow.rstrip().removesuffix("\\").strip())
                if not follow.rstrip().endswith("\\"):
                    break
            found.append(" ".join(command))
    # The build stage installs `musl-dev`; the runtime install is the one carrying the desktop.
    desktop = [command for command in found if "openbox" in command]
    assert desktop, "no `RUN apk add` installs the desktop"
    return desktop[-1]


def png_size(data: bytes) -> tuple[int, int]:
    assert data[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    assert data[12:16] == b"IHDR", "no IHDR"
    width, height = struct.unpack(">II", data[16:24])
    return width, height


class RoutesAreAuthenticatedAndLoopbackOnly(unittest.TestCase):
    def setUp(self) -> None:
        self.main = source("main.rs")
        self.browser = source("bot_browser.rs")

    def test_every_route_is_mounted_on_the_main_router(self) -> None:
        # The main router is the authenticated one. The `/v1/browser/*` family (the sign-in
        # extension) is deliberately NOT here — it is on its own loopback port — so this must name
        # the bots routes and not that one.
        for (verb, path), handler in BROWSER_ROUTES.items():
            with self.subTest(route=f"{verb} {path}"):
                self.assertIn(f'"{path}"', self.main, f"{path} is not mounted")
                self.assertIn(handler, self.main, f"{path} does not call {handler}")

    def test_every_handler_goes_through_the_one_gate(self) -> None:
        # `gate` is the single place that calls `require_device`; every handler must call it first.
        gate = fn_body(self.browser, "gate")
        self.assertIn("require_device", gate, "the gate no longer authenticates")
        for handler in sorted(set(BROWSER_ROUTES.values())):
            with self.subTest(handler=handler):
                body = fn_body(self.browser, handler)
                self.assertIn("gate(&st, &headers", body, f"{handler} does not gate the request")

    def test_the_debugging_port_is_loopback_and_never_published(self) -> None:
        self.assertIn('"--remote-debugging-address=127.0.0.1"', self.browser)
        self.assertIn("--remote-debugging-port=", self.browser)
        dockerfile = read(FULLFILE)
        self.assertNotIn("9222", dockerfile, "a debugging port must never be EXPOSEd")
        runtime = dockerfile.splitlines()
        exposes = [line for line in runtime if line.strip().upper().startswith("EXPOSE")]
        self.assertEqual([line.split()[-1] for line in exposes], ["8788"], "only 8788 may be EXPOSEd")
        compose = read(COMPOSE)
        self.assertNotIn("9222", compose, "compose must not publish the debugging port")
        self.assertNotIn("8790", compose, "the sign-in channel must stay unpublished too")

    def test_the_browser_route_family_is_not_the_signin_channel(self) -> None:
        # Two modules, two browsers. A rename that merged them would put device auth on the
        # extension's socket (breaking sign-in) or take it off these routes (leaking sessions).
        signin = source("browser.rs")
        self.assertIn("DUNED_BROWSER_PORT", signin)
        self.assertNotIn("remote-debugging", signin)
        self.assertIn("require_device", self.browser)
        self.assertIn("not `browser.rs`", self.browser)


class TheImageStaysRustFirst(unittest.TestCase):
    def setUp(self) -> None:
        self.dockerfile = read(FULLFILE)

    def test_no_interpreter_is_installed_for_the_desktop_or_the_browser(self) -> None:
        code = "\n".join(
            line for line in self.dockerfile.splitlines() if not line.lstrip().startswith("#")
        )
        # The rule is about the *runtime* image. A harness that is not a Rust binary may bring its
        # own runtime — `codex` is Node — so the check is on the final stage, and the only Node in it
        # may be the copy out of the harness stage that built it.
        stages = re.split(r"(?m)^FROM ", code)
        runtime = stages[-1]
        # `python3` is installed on purpose — for the bot's own scripts, the same reason Node is here
        # for the npm harnesses (`Tests/test_runtime_ships_python_for_the_bot.py` pins it) — and npm
        # is here with that Node tree so a harness package can be updated from Settings. What must
        # never appear is an *installer for the image* (an apk/language package step) or a build
        # toolchain: npm fetches harness packages, nothing here is built with it.
        for needle in ["python-slim", "pip install", "apk add --no-cache npm", "nodejs", "gcc",
                       "musl-dev", "build-base"]:
            self.assertNotIn(needle, runtime, f"the runtime image must not involve {needle!r}")
        # `node` may only arrive from a harness stage (the copy) or be *referenced* by a path that
        # already exists there — the Codex shim is a symlink into `/usr/local/lib/node_modules`, and a
        # line that links to it installs nothing. What must never appear is an installer.
        for line in runtime.splitlines():
            if "node" not in line:
                continue
            allowed = (
                line.startswith("COPY --from=")
                or line.startswith("RUN ln -s")
                or line.strip().startswith("ln -s")
                # a continuation line of the same RUN (` && ln -s …`)
                or line.strip().startswith("&& ln -s")
                or "/usr/local/lib/node_modules" in line
            )
            self.assertTrue(
                allowed,
                f"node is installed in the runtime image, not copied from a harness stage: {line}",
            )
            self.assertNotIn("npm install", line, f"an installer ran in the runtime stage: {line}")
        # And the browser is driven by our own client, not by a package that ships one.
        self.assertNotIn("puppeteer", code)
        self.assertNotIn("playwright", code)
        self.assertNotIn("selenium", code)

    def test_the_desktop_packages_are_the_launchers_own_table(self) -> None:
        # `desktop::COMPONENTS` is the package list; this reads the table and requires every package
        # in it to be installed in the image, so the two cannot drift.
        desktop = source("desktop.rs")
        table = desktop.split("pub const COMPONENTS", 1)[1].split("];", 1)[0]
        packages = re.findall(r'package:\s*"([^"]+)"', table)
        self.assertGreaterEqual(len(packages), 6, "the desktop table lost components")
        install = apk_add_command(self.dockerfile)
        self.assertIn("openbox", install, "the full image has no desktop install")
        for package in packages:
            with self.subTest(package=package):
                self.assertIn(package, install.split(), f"{package} is not installed in the image")

    def test_the_slim_image_is_untouched(self) -> None:
        code = "\n".join(
            line for line in read(SLIMFILE).splitlines() if not line.lstrip().startswith("#")
        )
        for needle in ["chromium", "openbox", "tint2", "pcmanfm", "lxterminal", "xvfb"]:
            self.assertNotIn(needle, code, f"the slim image must not gain {needle}")

    def test_the_slim_image_still_prints_its_size(self) -> None:
        # The slim image's size is a promise to the operator; the docs name it.
        readme = read(ROOT / "deploy" / "docker" / "README.md")
        self.assertRegex(readme, r"slim[^\n]*\d+\s?MB", "the slim image's measured size is gone")


class TheWallpaperIsShippedNotFetched(unittest.TestCase):
    def test_the_wallpaper_is_a_real_png_of_desktop_size(self) -> None:
        wallpaper = ASSETS / "desktop" / "wallpaper.png"
        self.assertTrue(wallpaper.is_file(), "the wallpaper asset is missing")
        data = wallpaper.read_bytes()
        width, height = png_size(data)
        self.assertGreaterEqual(width, 1024)
        self.assertGreaterEqual(height, 700)
        self.assertLess(len(data), 400 * 1024, "a wallpaper embedded in the binary stays small")

    def test_it_is_embedded_and_never_fetched(self) -> None:
        desktop = source("desktop.rs")
        self.assertIn('include_bytes!("../assets/desktop/wallpaper.png")', desktop)
        body = desktop.split("mod tests", 1)[0]
        # `http://openbox.org/…` is an XML namespace identifier, not a fetch. A downloader would be.
        for needle in ["curl ", "wget ", "reqwest", "ureq", "hyper::Client"]:
            self.assertNotIn(needle, body, f"the desktop must not fetch anything: {needle}")
        start = read(ASSETS / "desktop" / "start.html")
        for needle in ["http://", "https://", "cdn."]:
            self.assertNotIn(needle, start, "the start page must render with no network")

    def test_the_desktop_has_every_piece_the_frame_needs(self) -> None:
        desktop = source("desktop.rs")
        for piece in ["openbox", "tint2", "pcmanfm", "lxterminal", "xwallpaper"]:
            self.assertIn(f'binary: "{piece}"', desktop, f"the session lost {piece}")
        for feature in ["panel_items = LTC", "time1_format", "launcher_item_app", "wallpaper="]:
            self.assertIn(feature, desktop, f"the panel/wallpaper config lost {feature!r}")


class TheBrowserLooksLikeABrowser(unittest.TestCase):
    def setUp(self) -> None:
        self.browser = source("bot_browser.rs")

    def test_the_identity_flags_and_the_shim_are_there(self) -> None:
        for flag in [
            "--disable-blink-features=AutomationControlled",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-dev-shm-usage",
            "--window-size=",
        ]:
            self.assertIn(flag, self.browser, f"the browser is started without {flag}")
        self.assertIn("Page.addScriptToEvaluateOnNewDocument", self.browser)
        self.assertIn("navigator", self.browser)
        self.assertIn("webdriver", self.browser)
        self.assertIn("Emulation.setTimezoneOverride", self.browser)
        self.assertIn("Emulation.setLocaleOverride", self.browser)

    def test_it_does_not_claim_to_defeat_anti_bot_services(self) -> None:
        # The honest sentence is the feature: a claim the code cannot keep is worse than none.
        doc = read(DOC)
        self.assertIn("does **not** defeat a commercial anti-bot service", doc)
        for service in ["Cloudflare", "DataDome"]:
            self.assertIn(service, doc, "the docs must name what this does not beat")

    def test_a_missing_browser_is_one_sentence_naming_the_install(self) -> None:
        refusal = fn_body(self.browser, "refusal")
        self.assertIn("apk add chromium", refusal)
        self.assertIn("apt-get install chromium", refusal)


class SecretsNeverReachTheBot(unittest.TestCase):
    def setUp(self) -> None:
        self.browser = source("bot_browser.rs")

    def test_fill_takes_a_vault_reference_and_reads_the_store_server_side(self) -> None:
        struct = self.browser.split("pub struct FillBody", 1)[1].split("}", 1)[0]
        for field in ["selector", "role", "item", "field"]:
            self.assertIn(field, struct, f"the fill body lost `{field}`")
        # The declarations, not the doc comments: a comment may *say* "never a value".
        fields = "\n".join(
            line for line in struct.splitlines() if not line.strip().startswith("//")
        )
        self.assertNotRegex(fields, r"\bvalue\b", "the fill body must not carry a value at all")
        body = fn_body(self.browser, "fill_route")
        self.assertIn("resolve_secret", body)
        self.assertLess(
            body.index("resolve_secret"),
            body.index("fill(&home"),
            "the secret must be resolved before the page is touched",
        )
        resolve = fn_body(self.browser, "resolve_secret")
        self.assertIn("secrets::get", resolve, "the value must come from the store, not the request")
        self.assertIn("name_for", resolve, "the item and field must be resolved by the store's own rule")

    def test_the_value_goes_to_the_page_through_insert_text(self) -> None:
        fill = fn_body(self.browser, "fill")
        self.assertIn("Input.insertText", fill)
        # And the answer has no field a value could sit in.
        self.assertIn("valueReturned", fill)
        self.assertNotIn("insertedValue", fill)

    def test_the_response_and_the_refusal_never_carry_the_value(self) -> None:
        fill = fn_body(self.browser, "fill")
        answer = fill.split("Ok(json!", 1)[-1]
        # The answer names the field's identity and nothing it contains.
        for leaked in ["\"value\": value", "text:", "secret:"]:
            self.assertNotIn(leaked, answer, f"the fill answer gained a {leaked!r} field")
        self.assertIn("valueReturned", answer)
        refusal = fn_body(self.browser, "resolve_secret")
        self.assertIn("never receives, types or prints", refusal)

    def test_eval_will_not_read_a_value_back_after_a_fill(self) -> None:
        guard = fn_body(self.browser, "reads_a_field_value")
        self.assertIn(".value", guard)
        evaluate = fn_body(self.browser, "eval")
        self.assertIn("recently_filled", evaluate)

    def test_the_skill_tells_the_bot_the_same_rules(self) -> None:
        skill = read(ASSETS / "agent-skills" / SKILL / "SKILL.md")
        self.assertIn("never see it", skill.replace("the password, you never see it", "never see it"))
        self.assertIn("Screenshot BEFORE you fill", skill)
        self.assertIn("do not read a field's value back", skill.lower().replace("’", "'"))
        self.assertIn("do not ask the owner for a password", skill.lower())
        self.assertIn("an anti-bot bypass", skill.lower())
        self.assertIn("does not pretend otherwise", skill.lower())
        self.assertIn("terms still apply", skill.lower())


class TheSkillIsBundledAndListed(unittest.TestCase):
    def test_the_skill_exists_with_frontmatter(self) -> None:
        path = ASSETS / "agent-skills" / SKILL / "SKILL.md"
        text = read(path)
        self.assertTrue(text.startswith("---\n"), "a skill needs frontmatter")
        self.assertIn(f"\nname: {SKILL}\n", text)
        self.assertRegex(text, r"\ndescription: .+\n")
        self.assertIn("managed_by: dune-bridge", text, "without the marker the installer will not own it")

    def test_it_is_in_the_bundled_table(self) -> None:
        skills = source("skills.rs")
        table = skills.split("pub const BUNDLED_SKILLS", 1)[1].split("\n];", 1)[0]
        self.assertIn(f'name: "{SKILL}"', table, "the skill is not bundled")
        self.assertIn(f'include_str!("../assets/agent-skills/{SKILL}/SKILL.md")', table)

    def test_no_placeholder_survives_and_the_routes_are_named(self) -> None:
        # `skills.rs` has a test that no rendered skill keeps `@@`, and every placeholder used here
        # must be one `render` replaces.
        text = read(ASSETS / "agent-skills" / SKILL / "SKILL.md")
        used = set(re.findall(r"@@([A-Z_]+)@@", text))
        self.assertTrue(used, "the skill names no host address at all")
        self.assertLessEqual(used, {"API", "TOKEN_FILE", "BIN", "CLI", "BROWSER"}, f"unknown placeholders: {used}")
        for route in ["/browser/navigate", "/browser/screenshot", "/browser/fill", "/desktop/windows"]:
            self.assertIn(route, text, f"the skill does not document {route}")

    def test_the_listing_route_reads_the_directory_the_installer_writes(self) -> None:
        # `/v1/bots/{bot}/skills` lists `<harness home>/.claude/skills`, and that is the directory
        # `skills::install` writes every bot's copy into. If either side moves, the row disappears.
        listing = source("bot_skills.rs")
        self.assertIn('.join(".claude")', listing)
        self.assertIn('.join("skills")', listing)
        installer = source("skills.rs")
        self.assertIn('pub const HARNESS_SKILLS_DIR: &str = ".claude/skills";', installer)
        self.assertIn("bot_targets", installer)
        self.assertIn("harness_home", installer)

    def test_the_bot_computer_skill_is_still_bundled(self) -> None:
        # One skill, one screen: the bot's own, driven through this host's routes. The old shared
        # desktop skill died with the engine it described.
        skills = source("skills.rs")
        self.assertIn('name: "bot-computer"', skills)
        self.assertNotIn('name: "bot-desktop"', skills)


class TheDocsDescribeIt(unittest.TestCase):
    def test_the_doc_exists_and_names_every_route(self) -> None:
        doc = read(DOC)
        for (_, path) in BROWSER_ROUTES:
            suffix = path.replace("/v1/bots/{profile}", "")
            self.assertIn(suffix, doc, f"{path} is not documented")

    def test_the_feature_matrix_has_the_browser_rows(self) -> None:
        matrix = read(MATRIX)
        for needle in ["/v1/bots/{bot}/browser/navigate", "/v1/bots/{bot}/browser/fill", "Chromium"]:
            self.assertIn(needle, matrix, f"FEATURE_MATRIX has no row for {needle}")

    def test_the_apps_doc_says_what_the_computer_is(self) -> None:
        apps = read(ROOT / "docs" / "APPS.md")
        self.assertIn("BOT-COMPUTER.md", apps, "APPS.md does not point at the bot computer's doc")


if __name__ == "__main__":
    unittest.main()
