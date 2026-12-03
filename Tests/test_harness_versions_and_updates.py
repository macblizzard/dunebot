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

    def test_no_package_manager_is_needed_for_the_image_to_run(self) -> None:
        # An update is optional: npm never reaches the runtime, so the route's refusal is the normal
        # answer inside this image and `Tests/test_rust_first.py` stays true.
        runtime = DOCKERFILE.split("FROM alpine:3.22\n", 1)[1]
        for needle in ("npm install", "apk add --no-cache npm", "nodejs"):
            self.assertNotIn(needle, runtime)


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
        self.assertIn('pub const PACKAGE_MANAGER: &str = "npm";', UPDATE)
        self.assertIn('this host has no `npm`', UPDATE)
        # A job, not a stream: an install can outlive a connection.
        self.assertIn('pub const RUNNING: &str = "running";', UPDATE)
        self.assertIn("StatusCode::ACCEPTED", UPDATE)

    def test_a_successful_update_stops_the_drivers_warm_children(self) -> None:
        self.assertIn("warm::Pool::shared().close_driver(driver_id).await", UPDATE)
        warm = (DUNED / "harness" / "warm.rs").read_text(encoding="utf-8")
        self.assertIn("pub async fn close_driver(&self, driver: &str) -> usize", warm)


if __name__ == "__main__":
    unittest.main()
