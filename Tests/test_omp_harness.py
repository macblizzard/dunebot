"""Oh My Pi (`omp`) is a harness, not a placeholder row.

The Providers panel used to list `omp` with `/data/harness/omp/auth.json` and the sentence *"This
harness reads no credential file this build knows about, so there is nowhere to put a login"* — a
path `omp` never reads, beside an instruction that told the owner nothing. This file is the guard
that it stays fixed, and it checks the four things that were wrong:

* **The driver is real.** `omp acp`, `OMP_BIN`, `PI_CODING_AGENT_DIR`, its own skills root and a
  `--model` argv — read out of `duned/src/harness/drivers.rs`.
* **No credential path is invented.** The `omp` entry names its own store file
  (`harness/omp/agent.db`, linked into every bot's agent directory), and no surface (web page,
  both apps, docs) names `harness/omp/auth.json` or any other `auth.json` for it.
* **The panel says what `omp` reads.** Its row is drawn from the facts (`models.yml`, `agent.db`,
  the provider variables, the login command), and the placeholder sentence is gone from all three
  renderers.
* **The image and the docs agree.** `omp` is baked into the full image as the checksum-pinned
  standalone binary, the slim image does not mention it at all, and the docs name the real config
  paths rather than a file that does not exist.

The Rust side of the same claims is tested in `drivers.rs` and `model_catalogue.rs`; this file is
here because two of the three renderers are Swift, which the Rust suite cannot see and this host
cannot compile.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
DRIVERS = ROOT / "duned" / "src" / "harness" / "drivers.rs"
CATALOGUE = ROOT / "duned" / "src" / "model_catalogue.rs"
CREDENTIALS = ROOT / "duned" / "src" / "harness" / "credentials.rs"
WEB_PANEL = ROOT / "duned" / "src" / "web" / "mod.rs"
MAC_PANEL = ROOT / "Apps" / "DuneMac" / "Views" / "ProvidersSettingsTab.swift"
IOS_PANEL = ROOT / "Apps" / "DuneMobile" / "Views" / "ProviderLoginsScreen.swift"
SKILLS_RUST = ROOT / "duned" / "src" / "bot_skills.rs"
HARNESS_DOC = ROOT / "docs" / "HARNESS.md"
RUST_FIRST = ROOT / "docs" / "RUST-FIRST.md"
FEATURE_MATRIX = ROOT / "docs" / "FEATURE_MATRIX.md"
FIXTURE = ROOT / "fixtures" / "omp-models.json"
DOCKER_FULL = ROOT / "deploy" / "docker" / "Dockerfile.full"
DOCKER_SLIM = ROOT / "deploy" / "docker" / "Dockerfile"

#: The sentence that must never come back. It claimed there was nowhere to put a login, which is not
#: true of `omp` — there is a file and a command, they are just not this host's to write.
PLACEHOLDER = "This harness reads no credential file"


def read(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8")


def omp_entry() -> str:
    """The `pub const OMP: Driver = …` block, from its doc comment to the closing brace."""
    text = read(DRIVERS)
    start = text.index("pub const OMP: Driver = Driver {")
    end = text.index("\n};", start) + len("\n};")
    return text[start:end]


class TheDriverIsReal(unittest.TestCase):
    def test_it_launches_omp_acp(self) -> None:
        entry = omp_entry()
        self.assertIn('program: "omp"', entry)
        self.assertIn('args: &["acp"]', entry, "the transport is `omp acp`, over stdio")

    def test_the_binary_can_be_named_by_the_environment(self) -> None:
        self.assertIn('bin_env: Some("OMP_BIN")', omp_entry())

    def test_the_agent_directory_is_the_isolation(self) -> None:
        entry = omp_entry()
        # `PI_CODING_AGENT_DIR` is the documented override (docs/models.md: "getAgentDir()"), and it
        # must be set explicitly: `Command` inherits this service's environment, so an inherited
        # value would give two bots one credential store.
        self.assertIn('("PI_CODING_AGENT_DIR", "{home}/.omp/agent")', entry)
        self.assertIn('("PI_CONFIG_DIR", ".omp")', entry)

    def test_a_pinned_model_rides_the_argv(self) -> None:
        self.assertIn('model_config: ModelConfig::Argv("--model")', omp_entry())

    def test_it_reads_its_own_skills_root(self) -> None:
        self.assertIn('skills_dir: Some(".omp/agent/skills")', omp_entry())
        # `omp` reads `.claude/skills` only at a *project* root, so a bot's own folder there would be
        # invisible to it. `.claude/skills` belongs to the opencode entry and to the fallback.
        self.assertNotIn(
            'skills_dir: Some(".claude/skills")',
            omp_entry(),
            "the omp entry must not claim the Claude root; its native provider scans its agent dir",
        )

    def test_install_state_asks_the_binary(self) -> None:
        text = read(DRIVERS)
        self.assertIn('version_args: &["--version"]', omp_entry())
        self.assertIn("pub fn install_state(", text)
        self.assertIn("version_answers(", text)
        # The panel's `installed` is the binary's answer, not a `PATH` sweep.
        self.assertIn(
            "installed: drivers::install_state(driver, path_env)",
            read(CREDENTIALS),
            "the Providers row must ask the binary, not look for a file on PATH",
        )

    def test_the_capabilities_are_the_ones_it_advertised(self) -> None:
        entry = omp_entry()
        for flag in ("images: true", "embedded_context: true", "session_load: true",
                     "session_steer: true"):
            self.assertIn(flag, entry, f"`omp acp` advertised this in `initialize`: {flag}")
        # The owner's report is the evidence: omp asks through `session/request_permission`.
        # Claiming otherwise made the table disagree with a prompt the app was already answering.
        self.assertIn("permission_requests: true", entry)
        self.assertIn("system_prompt: false", entry)


class NoCredentialPathIsInvented(unittest.TestCase):
    def test_the_driver_names_its_own_store_file(self) -> None:
        # The merge made one login shape for all three drivers: `auth_file` names the file the host
        # keeps one copy of and links into every bot. For `omp` that file is its store, not a JSON
        # document this host writes — the key still goes in through `omp auth import`.
        entry = omp_entry()
        self.assertIn('auth_file: Some(".omp/agent/agent.db")', entry)
        self.assertIn("key_sink: KeySink::CliImport", entry)
        self.assertNotIn("auth.json", entry)

    def test_no_surface_names_an_omp_auth_json(self) -> None:
        for path in (WEB_PANEL, MAC_PANEL, IOS_PANEL, HARNESS_DOC, CREDENTIALS):
            text = read(path)
            self.assertNotRegex(
                text,
                r"harness/omp/auth\.json|\{home\}/auth\.json",
                f"{path.name} names a credential file for omp that it never reads",
            )

    def test_the_panel_builds_the_row_from_facts(self) -> None:
        # The credential facts come from the driver table (a `Store`), so the panel cannot describe
        # a path the table does not carry.
        self.assertIn("store: Some(Store {", omp_entry())
        for field in ("config_files", "store_file", "login", "env"):
            self.assertIn(field, read(DRIVERS), f"`Store` lost `{field}`")
        self.assertIn("pub fn auth_facts(", read(CREDENTIALS))
        self.assertIn("pub fn auth_lines(", read(CREDENTIALS))
        # Presence, never a value: the fact type has no field a key could travel in.
        self.assertNotRegex(
            read(CREDENTIALS),
            r"struct (EnvFact|AuthFacts|PathFact) \{[^}]*\b(value|key|secret)\b\s*:",
            "a credential fact grew a field a secret could travel in",
        )

    def test_the_write_routes_refuse_it_by_name(self) -> None:
        text = read(CREDENTIALS)
        self.assertIn("no_credential_file", text)
        self.assertIn("keeps its provider logins in its own agent directory", text)


class ThePanelIsTruthful(unittest.TestCase):
    def test_the_placeholder_sentence_is_gone_from_every_renderer(self) -> None:
        for path in (WEB_PANEL, MAC_PANEL, IOS_PANEL):
            self.assertNotIn(
                PLACEHOLDER,
                read(path),
                f"{path.name} still tells the owner there is nowhere to put an omp login",
            )

    def test_the_web_panel_prints_the_lines_and_the_variables(self) -> None:
        text = read(WEB_PANEL)
        self.assertIn("@for line in &driver.lines", text, "the web panel does not print the facts")
        self.assertIn("@for env in &driver.auth.env", text, "the panel does not list the variables")
        self.assertIn('@if env.present { "set" } @else { "not set" }', text,
                      "a variable's state must be drawn, and it is presence only")

    def test_the_panes_carry_no_per_driver_copy_of_their_own(self) -> None:
        # One builder in Rust (`credentials::auth_lines`) is the only place a driver is described,
        # and the browser's providers page is where those lines are printed. The app rows stopped
        # printing them (ambient text, removed on the owner's ask), so what must not come back is an
        # app-side sentence that names one driver differently from another.
        for path in (MAC_PANEL, IOS_PANEL):
            text = read(path)
            self.assertNotIn("driver.lines", text,
                             f"{path.name} prints the host's per-driver lines again")
            for driver in ("opencode", "codex", "omp"):
                self.assertNotIn(f'"{driver} is not installed', text)
        web = read(ROOT / "duned" / "src" / "web" / "mod.rs")
        self.assertIn("for line in &driver.lines", web)

    def test_the_two_harnesses_are_told_apart(self) -> None:
        # `supported` (a writable credential file) is *not* "can I sign in": omp can, by command.
        text = read(CREDENTIALS)
        self.assertIn('kind: "json-file"', text)
        self.assertIn('kind: "agent-store"', text)


class TheModelListIsOmpSOwn(unittest.TestCase):
    def test_the_catalogue_asks_omp_models_json(self) -> None:
        text = read(CATALOGUE)
        self.assertIn('"omp" => {', text)
        self.assertIn('&["models", "--json"]', text,
                      "omp has a machine-readable listing; a human table is not a parser target")
        self.assertIn("pub fn parse_omp_models_json(", text)
        self.assertIn("contextWindow", text, "the window omp states is the composer's denominator")

    def test_no_credential_means_oms_own_sentence(self) -> None:
        text = read(CATALOGUE)
        self.assertIn("OMP_NO_MODELS_NOTE", text)
        self.assertIn("omp listed no models", text)
        # The OpenCode stub must not be offered for an omp bot.
        block = text[text.index("// 4. A store-backed driver"):text.index("// 5. Nothing on disk")]
        self.assertIn("if driver == \"omp\"", block)
        self.assertIn("models: Vec::new()", block)

    def test_the_fixture_is_a_real_answer(self) -> None:
        document = json.loads(read(FIXTURE))
        models = document["models"]
        self.assertEqual(len([m for m in models if m.get("kind") == "chat"]), 69)
        self.assertTrue(all(m["kind"] == "chat" for m in models))
        self.assertTrue(all(m["provider"] in ("anthropic", "google") for m in models))
        by_id = {f'{m["provider"]}/{m["id"]}': m for m in models}
        self.assertEqual(by_id["anthropic/claude-haiku-4-5"]["contextWindow"], 200_000)
        self.assertEqual(by_id["anthropic/claude-fable-5"]["contextWindow"], 1_000_000)
        # The id a binding stores is `provider/id`, taken from the document rather than re-derived.
        self.assertEqual(by_id["anthropic/claude-haiku-4-5"]["selector"],
                         "anthropic/claude-haiku-4-5")


class SkillsGoWhereTheHarnessLooks(unittest.TestCase):
    def test_the_skills_routes_ask_the_driver(self) -> None:
        self.assertIn("bound.driver.skills_dir(&harness_home)", read(SKILLS_RUST))
        self.assertIn("skills_relative_dir", read(SKILLS_RUST))
        # The bundled-skill install and the target list use the same answer.
        text = read(ROOT / "duned" / "src" / "skills.rs")
        self.assertIn("pub fn harness_skills_root(", text)
        self.assertNotIn(
            '.join(HARNESS_SKILLS_DIR);\n            (format!("bot:{bot}"), root)',
            text,
            "a bot's skills root is built from the driver, not from the opencode constant",
        )


class TheImageAndTheDocs(unittest.TestCase):
    def test_omp_is_baked_into_the_full_image_as_a_pinned_binary(self) -> None:
        text = read(DOCKER_FULL)
        self.assertRegex(text, r"ARG OMP_VERSION=\d+\.\d+\.\d+")
        self.assertRegex(text, r"OMP_SHA256_X64=[0-9a-f]{64}", "the download is checksum-pinned")
        self.assertIn("omp-linux-musl-${arch}", text)
        self.assertIn('echo "${sha}  omp" | sha256sum -c -', text)
        self.assertIn("/harness/bin/omp --version", text,
                      "a corrupt download must fail the build, not the first turn")
        self.assertIn("COPY --from=harness /harness/bin/omp /usr/local/bin/omp", text)

    def test_the_slim_image_is_untouched(self) -> None:
        text = read(DOCKER_SLIM)
        # Word-boundary `omp`, because "compose" is in the header and is not a harness.
        self.assertIsNone(re.search(r"\bomp\b", text), "the slim image gained the omp harness")
        self.assertNotIn("opencode", text, "the slim image gained a harness")
        self.assertNotIn("npm", text, "the slim image gained a package manager")
        self.assertNotIn("node:", text, "the slim image gained a Node base")
        self.assertIn("gcr.io/distroless/static-debian12:nonroot", text,
                      "the slim runtime is still the distroless static image")

    def test_the_docs_name_the_real_paths(self) -> None:
        text = read(HARNESS_DOC)
        for needle in (
            "omp acp",
            "PI_CODING_AGENT_DIR",
            "models.yml",
            "agent.db",
            "omp login",
            ".omp/agent/skills",
            "omp models --json",
        ):
            self.assertIn(needle, text, f"docs/HARNESS.md does not name {needle!r}")
        self.assertNotIn("harness/omp/auth.json", text, "the docs must not name an invented file")

    def test_the_harness_exception_is_where_the_rule_lives(self) -> None:
        text = read(RUST_FIRST)
        # The rule itself is pinned by `Tests/test_rust_first.py`; this checks that the *exception*
        # is recorded next to it rather than only in a commit message.
        self.assertIn("No interpreter runs inside the Dunebot container.", text)
        self.assertIn("omp", text,
                      "a harness binary that embeds its own runtime is an exception to the rule; "
                      "docs/RUST-FIRST.md is where that exception is recorded")
        self.assertIn("libstdc++", text, "the exception must say what the binary actually needs")

    def test_the_feature_matrix_separates_the_two_logins(self) -> None:
        text = read(FEATURE_MATRIX)
        # The harness credential writer is opencode's `auth.json` shape; `omp` (and Codex) are
        # refused with `use_provider_route`, pointing at `/v1/providers/…`.
        self.assertIn("use_provider_route", text)
        self.assertIn("harness/.omp/agent/skills", text)


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
