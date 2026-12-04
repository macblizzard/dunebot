"""Two features, pinned against the source that has to keep them true.

**DeepSeek Harness is a fourth driver.** The table is data — one `const` and no `match` on driver id —
and this guard reads the entry, its credential sink and the image's install so a rename in any of the
three cannot leave a driver that compiles but cannot log in or cannot be found.

**A harness can report and move its version from the apps.** `GET /v1/harness` answers one row per
driver with the version the binary printed and the pin the image was built with; `POST
/v1/harness/{driver}/update` installs into `/data/harness/bin` on the volume, which `PATH` puts ahead
of the image's copy. These assertions are about the wiring a compiler cannot check: the route is
registered, the volume is the target, the image publishes its pins, and the version board cannot
carry a credential.

The behavioural half lives in Rust (`duned/src/harness/update.rs` and the driver-table tests): a
stub `npm` proves the install lands beside the prefix's `bin`, an empty `PATH` proves the refusal is
one sentence, and serialising the board proves no field can hold a key.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DUNED = ROOT / "duned" / "src"
DRIVERS = (DUNED / "harness" / "drivers.rs").read_text(encoding="utf-8")
UPDATE = (DUNED / "harness" / "update.rs").read_text(encoding="utf-8")
WEB_UPDATE = (DUNED / "web" / "harness_update.rs").read_text(encoding="utf-8")
WEB_ASSETS = (DUNED / "web" / "assets.rs").read_text(encoding="utf-8")
MAIN = (DUNED / "main.rs").read_text(encoding="utf-8")
DOCKERFILE = (ROOT / "deploy" / "docker" / "Dockerfile.full").read_text(encoding="utf-8")


class DeepSeekHarnessIsAFourthDriver(unittest.TestCase):
    def test_the_table_has_the_entry_and_the_table_is_still_just_a_list(self) -> None:
        self.assertIn("pub const DSH: Driver = Driver {", DRIVERS)
        self.assertRegex(DRIVERS, r"pub const DRIVERS: &\[Driver\] = &\[OPENCODE, OMP, CODEX, DSH\];")

    def test_it_is_started_as_dsh_profile_acp(self) -> None:
        entry = DRIVERS.split("pub const DSH: Driver = Driver {", 1)[1]
        self.assertIn('id: "dsh"', entry)
        self.assertIn('display_name: "DeepSeek Harness"', entry)
        self.assertIn('program: "dsh"', entry)
        self.assertIn('bin_env: Some("DSH_BIN")', entry)
        self.assertIn('args: &["--profile", "acp"]', entry)
        self.assertIn('("DSH_HOME", "{home}/.dsh")', entry)

    def test_it_claims_only_what_its_acp_contract_states(self) -> None:
        entry = DRIVERS.split("pub const DSH: Driver = Driver {", 1)[1]
        # The profile's README: resume and MCP servers are in; images, audio, embedded context and
        # systemPrompt are not; one in-flight prompt per session means no steering.
        for yes in ("session_load: true", "session_mcp_servers: true", "permission_requests: true"):
            self.assertIn(yes, entry)
        for no in ("images: false", "audio: false", "embedded_context: false",
                   "system_prompt: false", "session_steer: false"):
            self.assertIn(no, entry)

    def test_its_login_is_written_the_way_opencode_and_omp_are(self) -> None:
        # One host-level file per driver, linked into every bot's home — the same rule as the others.
        self.assertIn('auth_file: Some(".dsh/.credentials.yaml")', DRIVERS)
        self.assertIn("key_sink: KeySink::CredentialsYaml", DRIVERS)
        self.assertIn('credential_vars: &[("deepseek", "DEEPSEEK_API_KEY")]', DRIVERS)
        self.assertIn('Some(drivers::KeySink::CredentialsYaml) => ".credentials.yaml"',
                      (DUNED / "harness" / "credentials.rs").read_text(encoding="utf-8"))


class TheImageInstallsAndPublishesIt(unittest.TestCase):
    def test_the_npm_stage_is_pinned_and_run(self) -> None:
        self.assertRegex(DOCKERFILE, r"ARG DSH_VERSION=\d+\.\d+")
        self.assertIn("FROM node:24-alpine AS dsh", DOCKERFILE)
        self.assertIn('"@deepseek-ai/dsh@${DSH_VERSION}"', DOCKERFILE)
        self.assertIn("&& dsh --version", DOCKERFILE)

    def test_the_runtime_links_it_without_copying_npms_shim(self) -> None:
        # `COPY` dereferences a symlink; the same trap Codex's shims documented.
        self.assertIn(
            "ln -s ../lib/node_modules/@deepseek-ai/dsh/lib/bin.js /usr/local/bin/dsh",
            DOCKERFILE,
        )
        self.assertNotIn("COPY --from=dsh /usr/local/bin/dsh", DOCKERFILE)

    def test_the_runtime_publishes_each_pin_for_the_version_board(self) -> None:
        for variable in ("OPENCODE", "OMP", "CODEX", "DSH"):
            self.assertIn(f"DUNEBOT_HARNESS_{variable}_VERSION=", DOCKERFILE)

    def test_the_volume_bin_is_ahead_of_the_image_copy_on_path(self) -> None:
        path_env = re.search(r'PATH="([^"]+)"', DOCKERFILE)
        if path_env is None:
            self.fail("the image sets no PATH")
        entries = path_env.group(1).split(":")
        self.assertEqual(entries[0], "/data/harness/bin",
                         "an update on the volume must shadow the image's copy")
        self.assertLess(entries.index("/data/harness/bin"), entries.index("/usr/local/bin"))

    def test_the_runtime_carries_npm_for_harness_updates(self) -> None:
        # Two of the four harnesses (`codex`, `dsh`) are npm packages, so a Settings update is an
        # `npm install` into the volume. The runtime gets the npm that came with the Node tree it
        # already copies — linked onto PATH and probed at build time — not `apk add npm`, which would
        # pull Alpine's second Node. Nothing is built with it.
        runtime = DOCKERFILE.split("FROM alpine:3.22\n", 1)[1]
        self.assertIn("ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm", runtime,
                      "the runtime has no npm, so codex and dsh can never update")
        self.assertIn("npm --version", runtime,
                      "the link is never proven in the stage that ships it")
        self.assertNotIn("apk add --no-cache npm", runtime, "a second Node for no reason")


class TheRoutesAreWired(unittest.TestCase):
    def test_the_version_board_and_the_update_verbs_are_registered(self) -> None:
        self.assertIn('.route("/v1/harness", get(harness::update::list_route))', MAIN)
        self.assertIn('"/v1/harness/{driver}/update"', MAIN)
        self.assertIn('"/v1/harness/{driver}/update/{job}"', MAIN)

    def test_the_board_is_device_authenticated_and_reads_no_credential(self) -> None:
        handler = UPDATE.split("pub async fn list_route", 1)[1].split("pub async fn", 1)[0]
        self.assertIn("require_device(&st, &headers)?", handler)
        # No path into `credentials`, and no field named like a secret.
        for forbidden in ("credentials::", "DEEPSEEK_API_KEY", "token"):
            self.assertNotIn(forbidden, handler)

    def test_the_install_target_is_the_volume_and_never_an_image_path(self) -> None:
        self.assertIn('pub const VOLUME_PREFIX: &str = "/data/harness";', UPDATE)
        self.assertIn('pub const VOLUME_BIN: &str = "/data/harness/bin";', UPDATE)
        self.assertIn("pub fn install_bin(prefix: &Path) -> PathBuf", UPDATE)
        guard = UPDATE.split("pub fn check_prefix", 1)[1].split("pub fn install", 1)[0]
        self.assertIn('"/usr"', guard)
        self.assertIn('"/opt"', guard)

    def test_the_update_refuses_plainly_when_npm_is_absent(self) -> None:
        # The full image ships npm, so this branch is unreachable on a normal install — but a host
        # that genuinely lacks it (the slim image, a hand-built container) still gets one sentence
        # naming the tool, not a stack trace.
        self.assertIn('pub const PACKAGE_MANAGER: &str = "npm";', UPDATE)
        self.assertIn('this host has no `npm`', UPDATE)
        # A job, not a stream: an install can outlive a connection.
        self.assertIn('pub const RUNNING: &str = "running";', UPDATE)
        self.assertIn("StatusCode::ACCEPTED", UPDATE)

    def test_a_successful_update_stops_the_drivers_warm_children(self) -> None:
        self.assertIn("warm::Pool::shared().close_driver(driver_id).await", UPDATE)
        warm = (DUNED / "harness" / "warm.rs").read_text(encoding="utf-8")
        self.assertIn("pub async fn close_driver(&self, driver: &str) -> usize", warm)


class TheBoardComparesTheNumberNotTheToolName(unittest.TestCase):
    """A host in step must not be told it is behind.

    Each CLI prints its own name beside the number (`opencode v2.4.3`, `omp/19.4.0`,
    `codex-cli 0.172.0`). Comparing the raw line against the image's plain pin called two of them
    "different" and drew an Update marker for an update that did not exist. These guards pin the
    one normaliser both sides go through, the unit cases that prove it, and the words a row uses
    when the image is the only way forward.
    """

    def test_the_normaliser_takes_the_first_version_shaped_run(self) -> None:
        self.assertIn("pub fn version_number(text: &str) -> Option<String>", UPDATE)
        for case in (
            'version_number("opencode v2.4.3").as_deref(), Some("2.4.3")',
            'version_number("omp/19.4.0").as_deref(), Some("19.4.0")',
            'version_number("codex-cli 0.172.0").as_deref(), Some("0.172.0")',
            'version_number("0.2.2-rc.5").as_deref(), Some("0.2.2-rc.5")',
        ):
            self.assertIn(case, UPDATE)

    def test_both_sides_are_normalised_before_comparing(self) -> None:
        body = UPDATE.split("pub fn relation(", 1)[1].split("/// One row of", 1)[0]
        self.assertIn("version_number(installed)", body)
        self.assertIn("version_number(built)", body)
        # The three lines the owner's host really printed, against the image's pins.
        for case in (
            'relation(Some("omp/19.4.0"), Some("19.4.0")), Relation::InStep',
            'relation(Some("opencode v2.4.3"), Some("2.4.3")), Relation::InStep',
            'relation(Some("codex-cli 0.172.0"), Some("0.172.0")), Relation::InStep',
            # A genuinely newer pin still reports an update.
            'relation(Some("omp/19.4.0"), Some("19.5.0")), Relation::BehindImage',
            'relation(Some("opencode v2.4.3"), Some("2.4.4")), Relation::BehindImage',
        ):
            self.assertIn(case, UPDATE)

    def test_a_driver_this_host_cannot_update_says_why_in_one_sentence(self) -> None:
        self.assertIn("pub fn image_tag() -> Option<String>", UPDATE)
        self.assertIn(
            "pub fn not_updatable_for(driver: &Driver, tag: Option<&str>, arch: &str) -> String",
            UPDATE,
        )
        self.assertIn(
            "pub fn not_updatable_with_tag(driver: &Driver, tag: Option<&str>) -> String", UPDATE
        )
        # The sentence names the architecture it has no binary for, and the image when it knows the
        # tag. There is no longer a sentence claiming an update only installs npm packages, because
        # a release driver *is* updatable now.
        self.assertIn("publishes no release binary for this host's {arch} architecture", UPDATE)
        self.assertIn("a newer image{image} is how it moves forward", UPDATE)
        self.assertNotIn("only installs npm", UPDATE)
        # The image tag is only claimed when the host was told it.
        self.assertIn('std::env::var("DUNEBOT_IMAGE_TAG")', UPDATE)
        self.assertIn("not_updatable_with_tag(driver, image_tag().as_deref())", UPDATE)
        # The unit cases: named when known, unnamed otherwise, and the architecture is a parameter
        # so the refusal can be proved without pretending to be another machine.
        self.assertIn('not_updatable_for(opencode, Some("dunebot:full-0.11.4"), "riscv64")', UPDATE)
        self.assertIn('not_updatable_for(opencode, None, "riscv64")', UPDATE)
        # The board carries the sentence, so the page and both apps print one copy of it.
        self.assertIn("pub note: Option<String>", UPDATE)
        self.assertIn("if !updatable && relation.update_available()", UPDATE)

    def test_the_page_prints_the_number_once_and_never_prefixes_the_raw_line(self) -> None:
        # The installed line is built from `version_number`; the raw `--version` line never takes a
        # `v`. The old shape was `"v" (version)`, which printed `vopencode v2.4.3`.
        self.assertIn("row.version_number", WEB_UPDATE)
        self.assertNotIn('"v" (version)', WEB_UPDATE)
        # The script's post-install refresh follows the same rule.
        self.assertIn("rows[i].version_number", WEB_ASSETS)
        self.assertNotIn('rows[i].version ? "v" + rows[i].version', WEB_ASSETS)

    def test_a_row_in_step_draws_no_marker_no_note_and_no_button(self) -> None:
        block = WEB_UPDATE.split("pub(super) fn versions", 1)[1]
        # Both the note and the button live under the one "behind" guard, so a row that agrees
        # cannot carry either.
        self.assertIn("@if row.update_available == Some(true) {", block)
        self.assertIn("@if row.updatable {", block)
        self.assertIn("@else if let Some(note) = &row.note", block)
        self.assertNotIn("@if row.updatable {", block.split("@if row.update_available == Some(true) {", 1)[0])

    def test_the_board_names_the_vendors_newest_version_as_a_third_fact(self) -> None:
        # The whole point: a current image is not the same answer as a current harness. The board
        # carries the vendor's newest version and says `behind-upstream` when the binary is older
        # than it, so Settings offers an update the image pin would have hidden.
        self.assertIn("pub upstream_version: Option<String>", UPDATE)
        self.assertIn("pub fn board_relation(", UPDATE)
        self.assertIn("pub async fn fetch_upstream_version(", UPDATE)
        self.assertIn('Relation::BehindUpstream => "behind-upstream"', UPDATE)
        # One lookup per driver per TTL, and an npm package answers from dist-tags.latest.
        self.assertIn("pub const UPSTREAM_TTL", UPDATE)
        self.assertIn("pub fn upstream_cache()", UPDATE)
        self.assertIn("dist-tags", UPDATE)
        # A failed lookup is null downstream, never a made-up version.
        self.assertIn("pub fn parse_npm_latest", UPDATE)
        self.assertIn("never invent a version", UPDATE)
        # The row's one-line version span is `v<installed> · image <pin>` and nothing else. The
        # vendor's number sat on it as `→ <upstream>` and truncated to `2.4…`; the marker names the
        # target instead, and the job's line keeps `from → to`.
        self.assertNotIn("data-harness-upstream", WEB_UPDATE)
        self.assertNotIn("harness-upstream", WEB_ASSETS)
        self.assertIn("data-harness-marker", WEB_UPDATE)


class EveryDriverUpdatesFromTheTable(unittest.TestCase):
    """All four harnesses move forward from Settings, and no route knows a driver id.

    The owner's rule is that a security fix in one harness must not need a new image, including for
    the two the image bakes. Which path a driver takes — npm packages or a vendor release binary —
    is a field of its table entry (`Driver::update_source`), so the board and the route read the same
    data and a fifth driver is one entry, not a new branch.
    """

    ENTRIES = ("OPENCODE", "OMP", "CODEX", "DSH")

    def entry(self, name: str) -> str:
        marker = f"pub const {name}: Driver = Driver {{"
        self.assertIn(marker, DRIVERS)
        return DRIVERS.split(marker, 1)[1].split("\npub const ", 1)[0]

    def test_every_shipped_driver_has_an_update_source(self) -> None:
        for name in self.ENTRIES:
            entry = self.entry(name)
            self.assertRegex(
                entry,
                r"update_source: UpdateSource::(Npm|Release)\(",
                f"{name} has no update source, so `updatable` would be false",
            )
        # The two the image bakes are release downloads; the other two are npm packages.
        for name in ("OPENCODE", "OMP"):
            self.assertIn("UpdateSource::Release(ReleaseSpec {", self.entry(name))
        for name in ("CODEX", "DSH"):
            self.assertIn("UpdateSource::Npm(", self.entry(name))

    def test_the_release_sources_name_the_assets_the_image_pins(self) -> None:
        opencode = self.entry("OPENCODE")
        self.assertIn('owner: "anomalyco"', opencode)
        self.assertIn('repo: "opencode"', opencode)
        for asset in ("opencode-linux-x64-musl.tar.gz", "opencode-linux-arm64-musl.tar.gz"):
            self.assertIn(asset, opencode)
            self.assertIn(asset, DOCKERFILE, "the table and the Dockerfile disagree on the asset")
        self.assertIn("Artifact::TarGz { member: \"opencode\" }", opencode)
        self.assertIn("Checksum::AssetDigest", opencode)

        omp = self.entry("OMP")
        self.assertIn('owner: "can1357"', omp)
        self.assertIn('repo: "oh-my-pi"', omp)
        for asset in ("omp-linux-musl-x64", "omp-linux-musl-arm64"):
            self.assertIn(asset, omp)
            self.assertIn(asset, DOCKERFILE, "the table and the Dockerfile disagree on the asset")
        self.assertIn("Artifact::Binary", omp)
        self.assertIn('Checksum::Sums("SHA256SUMS.txt")', omp)

    def test_updatable_is_the_tables_answer_and_not_a_list_of_ids(self) -> None:
        # The old shape was a `PACKAGES` slice keyed by driver id, which is the special case this
        # removes: opencode and omp were absent from it and therefore unupdatable by construction.
        self.assertNotIn("pub const PACKAGES", UPDATE)
        self.assertNotIn("pub fn packages(", UPDATE)
        self.assertIn("pub fn can_update(driver: &Driver, arch: &str) -> bool", UPDATE)
        self.assertIn("pub fn npm_packages(driver: &Driver)", UPDATE)
        self.assertIn("pub fn release_spec(driver: &Driver)", UPDATE)
        # The board and the POST both take the answer from the entry.
        self.assertIn("let updatable = can_update(driver, std::env::consts::ARCH);", UPDATE)
        self.assertIn("if !can_update(driver, std::env::consts::ARCH)", UPDATE)

    def test_no_route_body_special_cases_a_driver_id(self) -> None:
        # Everything above the test module is shipped code. A quoted id there would be a branch
        # that keeps working for four drivers and silently stops for the fifth.
        shipped = UPDATE.split("#[cfg(test)]", 1)[0]
        for driver in ("opencode", "omp", "codex", "dsh"):
            self.assertNotIn(f'"{driver}"', shipped, f"the update route names {driver} directly")

    def test_the_image_describes_its_pins_as_the_starting_version(self) -> None:
        self.assertIn("the version a fresh container starts with", DOCKERFILE)
        # And the volume's bin really is first: an update that PATH does not read is not an update.
        path_env = re.search(r'PATH="([^"]+)"', DOCKERFILE)
        if path_env is None:
            self.fail("the image sets no PATH")
        self.assertEqual(path_env.group(1).split(":")[0], "/data/harness/bin")


if __name__ == "__main__":
    unittest.main()
