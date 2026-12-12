"""The installer is the only way a host gets duned, so it is checked as a program, not as prose.

Two kinds of assertion here, both house style:

* source-level guards on the contract that spans three files — `setup/install.sh`, the release
  workflow, and the asset names. The installer builds `duned-<platform>` and reads `SHA256SUMS`;
  if the workflow names either differently, the first install on a fresh host is a 404.
* runtime tests that run the real script against a **local fake release** (a `file://` directory of
  assets and a `SHA256SUMS` generated here). No network, no GitHub, no root: `id` is stubbed to report
  0 so the script takes its root paths inside a temporary directory, and `systemctl`/`curl` are stubs
  so nothing on the test machine is touched.

The retired Python bridge's installer tests (`test_dune_cli.py`, `test_installer_bot_desktop.py`)
went with the code they exercised.
"""
from __future__ import annotations

import hashlib
import os
import platform
import plistlib
import re
import shutil
import subprocess
import shlex
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
INSTALLER = ROOT / "setup" / "install.sh"
INSTALL = INSTALLER.read_text(encoding="utf-8")
WORKFLOW = (ROOT / ".github" / "workflows" / "duned-release.yml").read_text(encoding="utf-8")

ASSETS = ["linux-x86_64", "linux-aarch64", "darwin-arm64", "darwin-x86_64"]


def host_asset() -> str:
    """The asset the installer resolves on this machine.

    The guard suite runs on x86_64 and on the arm64 CI runner. Laying out only `linux-x86_64`
    makes the installer ask for a file nobody wrote, which reads as "could not download" — thirteen
    tests failed that way before any of them reached what they prove.
    """
    machine = platform.machine().lower()
    arm = machine in ("arm64", "aarch64")
    if sys.platform == "darwin":
        return "darwin-arm64" if arm else "darwin-x86_64"
    return "linux-aarch64" if arm else "linux-x86_64"


HOST = host_asset()


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def write_stubs(directory: Path, uname: str = "") -> None:
    """Stand-ins for the three host commands the installer calls.

    `id -u` reporting 0 lets the script take its root-only paths against a temporary prefix, which is
    what makes a full install testable without sudo. `systemctl` says yes and touches nothing.
    `curl` delegates to the real one, except for the health check, which is answered locally.
    """
    real_id = shutil.which("id") or "/usr/bin/id"
    real_curl = shutil.which("curl") or "/usr/bin/curl"
    scripts = {
        "id": f"""#!/bin/sh
case "$1" in
  -u) echo 0 ;;
  *) exec {real_id} "$@" ;;
esac
""",
        "systemctl": "#!/bin/sh\necho active\nexit 0\n",
        "curl": f"""#!/bin/sh
for arg in "$@"; do
  case "$arg" in
    *v1/health*) echo '{{"status":"ok","protocol_version":3,"ws":true}}'; exit 0 ;;
  esac
done
exec {real_curl} "$@"
""",
    }
    if uname:
        scripts["uname"] = f"#!/bin/sh\necho {uname}\n"
    for name, body in scripts.items():
        path = directory / name
        path.write_text(body, encoding="utf-8")
        path.chmod(0o755)


def fake_binary() -> str:
    return """#!/bin/sh
case "$1" in
  --version) echo "duned 0.2.0-test" ;;
  --gateway-check) echo "gateway-check: clear for $DUNED_ENGINE_HOME" ;;
  pair)
    host=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --host) host=$2; shift 2 ;;
        *) shift ;;
      esac
    done
    if [ -n "${PAIR_LOG:-}" ]; then printf '%s\\n' "$DUNE_HOME" >> "$PAIR_LOG"; fi
    printf 'pairing code  250240\\n'
    printf 'pairing URL   https://%s/?code=250240\\n' "${host:-localhost}"
    ;;
esac
exit 0
"""


# A `tailscale` stand-in. Written by each test with the node state and serve config it wants to
# pretend this host has, and it records every invocation, so an assertion can say what the
# installer actually asked tailscale to do. Nothing here reaches a real tailnet.
def tailscale_stub(status_json: str, serve_json: str, log: Path,
                   serve_exit: int = 0, off_exit: int = 0) -> str:
    return f"""#!/bin/sh
printf '%s\\n' "$*" >> '{log}'
case "$1" in
  status) printf '%s\\n' '{status_json}' ; exit 0 ;;
  serve)
    case "$2" in
      status) printf '%s\\n' '{serve_json}' ; exit 0 ;;
      --bg) exit {serve_exit} ;;
      --https=443) exit {off_exit} ;;
    esac ;;
esac
exit 0
"""


class InstallerCase(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.addCleanup(self._tmp.cleanup)
        self.stubs = self.root / "stubs"
        self.stubs.mkdir()
        self.serve_log = self.root / "serve.log"
        # Present and logged out by default: a test that does not ask to publish must never reach
        # a real tailnet, and DUNE_TAILSCALE keeps this off PATH's real binary either way.
        self.tailscale = self.stubs / "tailscale"
        self.set_tailscale(logged_in=False)
        self.env = {
            "HOME": str(self.root),
            "TMPDIR": str(self.root),
            "PATH": f"{self.stubs}{os.pathsep}{os.environ.get('PATH', '')}",
            "DUNE_CONF": str(self.root / "conf"),
            "DUNE_UNIT_DIR": str(self.root / "units"),
            "DUNE_TAILSCALE": str(self.tailscale),
        }

    def set_tailscale(self, logged_in: bool = True, dns: str = "dune.example.ts.net.",
                      serve: str = "{}", serve_exit: int = 0, off_exit: int = 0) -> None:
        status = (
            f'{{"BackendState":"Running","Self":{{"DNSName":"{dns}"}}}}'
            if logged_in
            else '{"BackendState":"NeedsLogin","Self":{"DNSName":""}}'
        )
        self.tailscale.write_text(
            tailscale_stub(status, serve, self.serve_log, serve_exit, off_exit),
            encoding="utf-8",
        )
        self.tailscale.chmod(0o755)

    def serve_calls(self) -> list[str]:
        if not self.serve_log.exists():
            return []
        return [line for line in self.serve_log.read_text(encoding="utf-8").splitlines() if line]

    def run_installer(self, *args: str, installer: Path = INSTALLER, **env: str) -> subprocess.CompletedProcess:
        merged = dict(self.env)
        merged.update(env)
        return subprocess.run(
            ["sh", str(installer), *args],
            capture_output=True, text=True, env=merged, timeout=120,
        )

    def make_release(self) -> Path:
        """A local release directory shaped exactly like the published one."""
        release = self.root / "release"
        release.mkdir()
        binary = release / f"duned-{HOST}"
        binary.write_text(fake_binary(), encoding="utf-8")
        binary.chmod(0o755)

        (release / "SHA256SUMS").write_text(
            f"{sha256(binary)}  duned-{HOST}\n",
            encoding="utf-8",
        )
        return release

    def install_args(self, name: str = "run") -> list[str]:
        base = self.root / name
        return [
            "--prefix", str(base / "opt"),
            "--state-dir", str(base / "state"),
            "--user", "root",
        ]


class TheInstallerShips2Paths(unittest.TestCase):
    """One script, two paths, and the checksum in front of the first."""

    def test_shebang_and_strict_mode_are_posix(self) -> None:
        self.assertTrue(INSTALL.startswith("#!/bin/sh"))
        self.assertIn("set -eu", INSTALL)
        self.assertNotIn("if [[", INSTALL, "POSIX sh has no [[ ]]")

    def test_the_download_path_names_the_published_asset(self) -> None:
        self.assertIn('asset="$BIN_NAME-$TARGET"', INSTALL)
        self.assertIn("releases/latest/download", INSTALL)
        self.assertIn("SHA256SUMS", INSTALL)
        for asset in ASSETS:
            self.assertIn(asset, INSTALL, f"the installer cannot name {asset}")

    def test_the_checksum_is_verified_before_the_binary_is_installed(self) -> None:
        verified = INSTALL.index('verify_checksum "$TMP/$asset" "$TMP/SHA256SUMS" "$asset"')
        installed = INSTALL.index('install -m 0755 "$TMP/$asset" "$BIN.new"')
        self.assertLess(verified, installed, "install before verify is a supply-chain hole")
        self.assertIn("sha256sum", INSTALL)
        self.assertIn("shasum -a 256", INSTALL, "macOS has no sha256sum")
        self.assertIn("checksum mismatch", INSTALL)

    def test_a_missing_checksum_entry_refuses_instead_of_warning(self) -> None:
        self.assertIn('fail "SHA256SUMS has no entry for $name"', INSTALL)
        block = INSTALL.split("verify_checksum()", 1)[1].split("\n}\n", 1)[0]
        self.assertNotIn("warn", block)

    def test_the_source_path_builds_the_same_binary(self) -> None:
        self.assertIn("--from-source", INSTALL)
        self.assertIn("cargo build --release --locked", INSTALL)
        self.assertIn('SOURCE_BIN="$target_dir/release/$BIN_NAME"', INSTALL)

    def test_every_option_the_docs_promise_exists(self) -> None:
        for flag in ("--from-source", "--prefix", "--state-dir", "--uninstall"):
            self.assertIn(f"{flag})", INSTALL, f"{flag} is documented but not parsed")
        self.assertIn("--purge", INSTALL)

    def test_it_does_not_start_the_download_when_it_cannot_identify_the_platform(self) -> None:
        platform = INSTALL.index("detect_target")
        download = INSTALL.index("download_binary", platform)
        self.assertLess(platform, download)


class ItFindsTheHostReleaseThroughAppBuilds(unittest.TestCase):
    """The feed is ordered by `created_at` and app builds fill its first page.

    On 2026-12-08 the newest host release (`duned-v0.11.38`) sat at position 51 of the public feed.
    A one-page scan answered nothing, the installer fell back to `releases/latest` — an app release
    that carries no `duned-<platform>` and no `SHA256SUMS` — and a fresh install died at the
    download. The scan walks pages the way the daemon's updater does.
    """

    def run_scan(
        self, pages: dict[int, list[str]], *, downloader: str = "curl"
    ) -> tuple[str, list[str]]:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for page, tags in pages.items():
                body = "".join(f'{{"tag_name": "{tag}"}}\n' for tag in tags)
                (root / f"page-{page}.json").write_text(body, encoding="utf-8")
            log = root / "requests.log"
            log.touch()
            stub = root / downloader
            stub.write_text(
                "#!/bin/sh\n"
                'url=""\n'
                'for arg in "$@"; do url=$arg; done\n'
                f'printf \'%s\\n\' "$url" >> \'{log}\'\n'
                'case "$url" in\n'
                '  *page=*) page=${url##*page=} ;;\n'
                '  *) page=1 ;;\n'
                "esac\n"
                f'cat "{root}/page-$page.json" 2>/dev/null || exit 1\n',
                encoding="utf-8",
            )
            stub.chmod(0o755)

            start = INSTALL.index("newest_host_tag() {")
            end = INSTALL.index("\n}\n", start) + 3
            script = root / "scan.sh"
            script.write_text(
                f"REPO=o/r\n{INSTALL[start:end]}\nnewest_host_tag\n", encoding="utf-8"
            )
            for program in ("cat", "grep", "sed", "sort", "head"):
                (root / program).symlink_to(shutil.which(program))
            env = dict(os.environ, PATH=str(root))
            done = subprocess.run(
                ["/bin/sh", str(script)], capture_output=True, text=True, env=env, timeout=60
            )
            self.assertEqual(done.returncode, 0, done.stderr)
            asked = [line.split("page=")[-1] for line in log.read_text().splitlines()]
            return done.stdout.strip(), asked

    def test_it_walks_past_a_page_of_app_releases(self) -> None:
        tag, asked = self.run_scan({
            1: ["v0.1.774", "v0.1.773"],
            2: ["v0.1.772", "duned-v0.12.3"],
            3: ["duned-v0.12.2"],
        })
        self.assertEqual(tag, "duned-v0.12.3")
        self.assertEqual(asked, ["1", "2", "3", "4"])

    def test_it_finds_the_host_release_with_wget_only(self) -> None:
        tag, asked = self.run_scan({
            1: ["v0.1.774"],
            2: ["duned-v0.12.3"],
            3: [],
        }, downloader="wget")
        self.assertEqual(tag, "duned-v0.12.3")
        self.assertEqual(asked, ["1", "2", "3"])

    def test_it_keeps_a_host_release_when_the_next_request_fails(self) -> None:
        tag, asked = self.run_scan({1: ["duned-v0.12.3", "v0.1.774"]})
        self.assertEqual(tag, "duned-v0.12.3")
        self.assertEqual(asked, ["1", "2"])

    def test_it_chooses_the_highest_host_version_on_the_page(self) -> None:
        tag, asked = self.run_scan({
            1: ["duned-v0.11.9", "v0.1.774", "duned-v0.11.10", "duned-v0.11.2"],
        })
        self.assertEqual(tag, "duned-v0.11.10")
        self.assertEqual(asked, ["1", "2"])

    def test_it_compares_host_versions_across_pages(self) -> None:
        tag, asked = self.run_scan({
            1: ["duned-v0.11.9"] + [f"v0.1.{n}" for n in range(39)],
            2: ["duned-v0.11.10"],
            3: [],
        })
        self.assertEqual(tag, "duned-v0.11.10")
        self.assertEqual(asked, ["1", "2", "3"])

    def test_an_empty_page_ends_the_listing(self) -> None:
        tag, asked = self.run_scan({1: ["v0.1.774"], 2: []})
        self.assertEqual(tag, "")
        self.assertEqual(asked, ["1", "2"])


class ItVerifiesWhatItDownloads(InstallerCase):
    def setUp(self) -> None:
        super().setUp()
        write_stubs(self.stubs)
        self.release = self.make_release()

    def test_a_local_release_installs_everything_it_promises(self) -> None:
        done = self.run_installer(
            *self.install_args(), DUNE_BASE_URL=f"file://{self.release}"
        )
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertIn(f"checksum ok: duned-{HOST}", done.stdout)

        binary = self.root / "run" / "opt" / "bin" / "duned"
        self.assertTrue(binary.is_file())
        self.assertTrue(os.access(binary, os.X_OK))

        env_file = (self.root / "conf" / "duned.env").read_text(encoding="utf-8")
        self.assertIn(f"DUNE_HOME={self.root / 'run' / 'state'}", env_file)
        self.assertIn("DUNED_PORT=8788", env_file)
        self.assertIn("DUNED_BROWSER_PORT=8790", env_file)
        self.assertEqual((self.root / "run" / "state").stat().st_mode & 0o777, 0o700)

        unit = (self.root / "units" / "duned.service").read_text(encoding="utf-8")
        self.assertIn(f"ExecStart={binary}", unit)
        self.assertIn("EnvironmentFile=-" + str(self.root / "conf" / "duned.env"), unit)

    def test_manual_start_quotes_install_paths(self) -> None:
        cat = self.stubs / "cat"
        cat.write_text(
            '#!/bin/sh\nif [ "$1" = /proc/1/comm ]; then echo init; '
            'else exec /bin/cat "$@"; fi\n',
            encoding="utf-8",
        )
        cat.chmod(0o755)
        args = self.install_args("Dune&Co")
        state = self.root / "Dune&Co" / "state"
        binary = self.root / "Dune&Co" / "opt" / "bin" / "duned"
        done = self.run_installer(*args, DUNE_BASE_URL=f"file://{self.release}")
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        command = next(line.split("start it by hand: ", 1)[1]
                       for line in done.stdout.splitlines() if "start it by hand: " in line)
        binary.write_text('#!/bin/sh\nprintf "%s\\n" "$DUNE_HOME"\n', encoding="utf-8")
        launched = subprocess.run(["sh", "-c", command], capture_output=True, text=True, timeout=5)
        self.assertEqual(launched.returncode, 0, launched.stderr)
        self.assertEqual(launched.stdout.strip(), str(state))
        self.assertIn(f"sudo DUNED_HOME='{state}' '{binary}' user add", done.stdout)

    def test_a_wget_only_install_checks_health_after_both_starts(self) -> None:
        self.set_tailscale(logged_in=True)
        health_log = self.root / "health.log"
        (self.stubs / "curl").unlink()
        for program in (
            "awk", "chmod", "chown", "cp", "cut", "grep", "head", "install", "mkdir",
            "mktemp", "mv", "rm", "sed", "sh", "tr",
        ):
            (self.stubs / program).symlink_to(shutil.which(program))
        checksum = "sha256sum" if shutil.which("sha256sum") else "shasum"
        (self.stubs / checksum).symlink_to(shutil.which(checksum))
        scripts = {
            "cat": "#!/bin/sh\nif [ \"$1\" = /proc/1/comm ]; then echo systemd; "
                   "else exec /bin/cat \"$@\"; fi\n",
            "sleep": "#!/bin/sh\nexit 0\n",
            "uname": "#!/bin/sh\ncase \"$1\" in -s) echo Linux ;; -m) echo x86_64 ;; esac\n",
            "wget": (
                '#!/bin/sh\n[ "$*" = "-q -O - http://127.0.0.1:8788/v1/health" ] || exit 1\n'
                f"echo healthy >> '{health_log}'\n"
            ),
        }
        for name, body in scripts.items():
            stub = self.stubs / name
            stub.write_text(body, encoding="utf-8")
            stub.chmod(0o755)
        asset = self.release / "duned-linux-x86_64"
        asset.write_text(fake_binary(), encoding="utf-8")
        (self.release / "SHA256SUMS").write_text(
            f"{sha256(asset)}  {asset.name}\n", encoding="utf-8"
        )

        done = self.run_installer(
            *self.install_args(), PATH=str(self.stubs),
            DUNE_BASE_URL=f"file://{self.release}",
        )
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertIn("health: http://127.0.0.1:8788/v1/health answers", done.stdout)
        self.assertIn("pairing host: dune.example.ts.net", done.stdout)
        self.assertEqual(health_log.read_text(encoding="utf-8").splitlines(), ["healthy", "healthy"])

    def test_a_tampered_asset_is_not_installed(self) -> None:
        sums = self.release / "SHA256SUMS"
        sums.write_text("0" * 64 + f"  duned-{HOST}\n", encoding="utf-8")
        done = self.run_installer(
            *self.install_args("bad"), DUNE_BASE_URL=f"file://{self.release}"
        )
        self.assertEqual(done.returncode, 1)
        self.assertIn("checksum mismatch", done.stderr)
        self.assertFalse((self.root / "bad" / "opt" / "bin" / "duned").exists(),
                         "a binary that failed verification was installed")

class ItConfiguresLaunchd(InstallerCase):
    def make_darwin_release(self) -> Path:
        write_stubs(self.stubs)
        uname = self.stubs / "uname"
        uname.write_text(
            '#!/bin/sh\ncase "$1" in -s) echo Darwin ;; -m) echo arm64 ;; esac\n',
            encoding="utf-8",
        )
        uname.chmod(0o755)
        release = self.make_release()
        binary = release / "duned-darwin-arm64"
        (release / f"duned-{HOST}").rename(binary)
        (release / "SHA256SUMS").write_text(
            f"{sha256(binary)}  {binary.name}\n", encoding="utf-8"
        )
        return release

    def test_launchd_uses_the_configured_browser_port(self) -> None:
        release = self.make_darwin_release()
        done = self.run_installer(
            *self.install_args(), "--no-serve", DUNE_BASE_URL=release.as_uri(),
            DUNED_PORT="8790", DUNED_BROWSER_PORT="8890",
        )
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        with (self.root / "conf" / "com.duned.plist").open("rb") as handle:
            env = plistlib.load(handle)["EnvironmentVariables"]
        self.assertEqual(env["DUNED_PORT"], "8790")
        self.assertEqual(env["DUNED_BROWSER_PORT"], "8890")

    def test_launchd_preserves_paths_with_xml_metacharacters(self) -> None:
        release = self.make_darwin_release()
        name = "Dune&Co"
        done = self.run_installer(
            *self.install_args(name), "--no-serve", DUNE_BASE_URL=release.as_uri()
        )
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        with (self.root / "conf" / "com.duned.plist").open("rb") as handle:
            plist = plistlib.load(handle)
        base = self.root / name
        self.assertEqual(plist["ProgramArguments"], [str(base / "opt/bin/duned")])
        self.assertEqual(plist["EnvironmentVariables"]["DUNE_HOME"], str(base / "state"))
        self.assertEqual(plist["StandardOutPath"], str(base / "state/duned.log"))
        self.assertEqual(plist["StandardErrorPath"], str(base / "state/duned.log"))


    def test_launchd_copy_command_preserves_the_config_path(self) -> None:
        release = self.make_darwin_release()
        conf = self.root / "Dune&Co"
        done = self.run_installer(
            *self.install_args(), "--no-serve", DUNE_BASE_URL=release.as_uri(),
            DUNE_CONF=str(conf),
        )
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        command = next(
            line.strip() for line in done.stdout.splitlines()
            if line.strip().startswith("sudo cp ")
        )
        words = shlex.shlex(command, posix=True, punctuation_chars=True)
        words.whitespace_split = True
        self.assertEqual(list(words), [
            "sudo", "cp", str(conf / "com.duned.plist"),
            "/Library/LaunchDaemons/com.duned.plist",
        ])


class ItBuildsFromSource(InstallerCase):
    def test_linux_without_a_release_asset_can_build_from_source(self) -> None:
        write_stubs(self.stubs)
        uname = self.stubs / "uname"
        uname.write_text(
            '#!/bin/sh\ncase "$1" in -s) echo Linux ;; -m) echo riscv64 ;; esac\n',
            encoding="utf-8",
        )
        uname.chmod(0o755)
        source = self.root / "source"
        crate = source / "duned"
        crate.mkdir(parents=True)
        (crate / "Cargo.toml").touch()
        (crate / "expected-source-checkout").touch()
        installer = source / "setup" / "install.sh"
        installer.parent.mkdir()
        shutil.copyfile(INSTALLER, installer)
        cargo = self.stubs / "cargo"
        cargo.write_text(
            "#!/bin/sh\nset -eu\n"
            "test -f expected-source-checkout\n"
            'test "$*" = "build --release --locked"\n'
            'target_dir=${CARGO_TARGET_DIR:-target}\n'
            'case "${CARGO_BUILD_TARGET:-}" in\n'
            '  "") output_dir="$target_dir/release" ;;\n'
            '  x86_64-unknown-linux-musl|host-tuple) '
            'output_dir="$target_dir/x86_64-unknown-linux-musl/release" ;;\n'
            '  targets/custom.json) output_dir="$target_dir/custom/release" ;;\n'
            '  *) exit 2 ;;\n'
            'esac\n'
            'mkdir -p "$output_dir"\n'
            "cat > \"$output_dir/duned\" <<'BINARY'\n"
            + fake_binary()
            + 'BINARY\nchmod +x "$output_dir/duned"\n',
            encoding="utf-8",
        )
        cargo.chmod(0o755)

        download = self.run_installer(*self.install_args("download"))
        self.assertEqual(download.returncode, 1)
        self.assertIn("unsupported platform: Linux riscv64", download.stderr)

        rustc = self.stubs / "rustc"
        rustc.write_text(
            "#!/bin/sh\ntest \"$1\" = -vV && echo 'host: x86_64-unknown-linux-musl'\n",
            encoding="utf-8",
        )
        rustc.chmod(0o755)
        for index, target in enumerate(
            ("x86_64-unknown-linux-musl", "host-tuple", "targets/custom.json")
        ):
            with self.subTest(target=target):
                prefix = f"targeted-{index}"
                targeted = self.run_installer(
                    *self.install_args(prefix), "--from-source",
                    installer=installer, CARGO_TARGET_DIR=f"target build {index}",
                    CARGO_BUILD_TARGET=target,
                )
                self.assertEqual(targeted.returncode, 0, targeted.stderr + targeted.stdout)
                self.assertTrue(os.access(self.root / prefix / "opt/bin/duned", os.X_OK))

        for index, target_dir in enumerate(("custom build", str(self.root / "absolute build"))):
            with self.subTest(target_dir=target_dir):
                prefix = f"custom-{index}"
                custom = self.run_installer(
                    *self.install_args(prefix), "--from-source",
                    installer=installer, CARGO_TARGET_DIR=target_dir,
                )
                self.assertEqual(custom.returncode, 0, custom.stderr + custom.stdout)
                self.assertTrue(os.access(self.root / prefix / "opt/bin/duned", os.X_OK))

        done = self.run_installer(
            *self.install_args(), "--from-source", installer=installer
        )
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        binary = self.root / "run" / "opt" / "bin" / "duned"
        self.assertTrue(os.access(binary, os.X_OK))


class ItRefusesWhatItCannotRun(InstallerCase):
    def test_an_unsupported_platform_says_what_is_supported(self) -> None:
        write_stubs(self.stubs, uname="FreeBSD")
        done = self.run_installer(*self.install_args())
        self.assertEqual(done.returncode, 1)
        self.assertIn("unsupported platform", done.stderr)
        for word in ("linux x86_64", "linux aarch64", "macOS arm64", "macOS x86_64"):
            self.assertIn(word, done.stderr)
        self.assertIn("--from-source", done.stderr, "refusing must leave a way forward")

    def test_both_ports_must_differ(self) -> None:
        write_stubs(self.stubs)
        for port in ("8788", "08788"):
            with self.subTest(port=port):
                done = self.run_installer(
                    *self.install_args(), DUNE_BASE_URL=self.root.as_uri(),
                    DUNED_BROWSER_PORT=port,
                )
                self.assertEqual(done.returncode, 1)
                self.assertIn("must differ", done.stderr)


class UninstallRemovesWhatWasInstalled(InstallerCase):
    def setUp(self) -> None:
        super().setUp()
        write_stubs(self.stubs)
        base = self.root / "gone"
        self.prefix, self.state = base / "opt", base / "state"
        self.conf = self.root / "conf"
        for path in (self.prefix / "bin", self.state):
            path.mkdir(parents=True)
        (self.prefix / "bin" / "duned").write_text(fake_binary(), encoding="utf-8")
        (self.state / "bridge.db").write_text("devices", encoding="utf-8")
        (self.conf).mkdir(exist_ok=True)
        (self.conf / "duned.env").write_text(f"DUNE_HOME={self.state}\n", encoding="utf-8")
        unit_dir = Path(self.env["DUNE_UNIT_DIR"])
        unit_dir.mkdir(exist_ok=True)
        (unit_dir / "duned.service").write_text("[Service]\n", encoding="utf-8")

    def uninstall(self, *extra: str) -> subprocess.CompletedProcess:
        return self.run_installer(
            "--uninstall", *extra,
            "--prefix", str(self.prefix),
            "--state-dir", str(self.state),
        )

    def test_it_removes_the_binary_and_config(self) -> None:
        done = self.uninstall()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertFalse((self.prefix / "bin" / "duned").exists())
        self.assertFalse((Path(self.env["DUNE_UNIT_DIR"]) / "duned.service").exists())
        self.assertFalse((self.conf / "duned.env").exists())

    def test_it_keeps_state_by_default_and_deletes_it_with_purge(self) -> None:
        self.uninstall()
        self.assertTrue((self.state / "bridge.db").is_file(),
                        "uninstall without --purge must keep paired devices")
        done = self.uninstall("--purge")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertFalse(self.state.exists(), "--purge must delete state")

    def test_purge_without_uninstall_is_refused(self) -> None:
        done = self.run_installer("--purge")
        self.assertEqual(done.returncode, 1)
        self.assertIn("--purge only makes sense with --uninstall", done.stderr)

    def test_it_removes_only_the_mapping_it_made(self) -> None:
        self.set_tailscale(
            logged_in=True,
            serve='{"TCP":{"443":{"HTTPS":true}},"Web":{"h.example.ts.net:443":'
                  '{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8788"},'
                  '"/podcast":{"Proxy":"http://127.0.0.1:9000"}}}}}',
        )
        done = self.uninstall()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("serve: removed the root mapping to http://127.0.0.1:8788", done.stdout)
        self.assertIn("serve --https=443 --set-path=/ off", self.serve_calls(),
                      "the root is removed by repeating its own flags, not with --bg off")

    def test_it_leaves_a_root_someone_else_owns(self) -> None:
        self.set_tailscale(
            logged_in=True,
            serve='{"TCP":{"443":{"HTTPS":true}},"Web":{"h.example.ts.net:443":'
                  '{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}',
        )
        done = self.uninstall()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("left in place", done.stdout)
        self.assertNotIn("serve --https=443 --set-path=/ off", self.serve_calls())
        self.assertIn("http://127.0.0.1:3000", done.stdout)


class ItPublishesTheService(InstallerCase):
    """The installer ends with a reachable host, or with the one command it could not run."""

    def setUp(self) -> None:
        super().setUp()
        write_stubs(self.stubs)
        self.release = self.make_release()
    def install(self, *extra: str, **env: str) -> subprocess.CompletedProcess:
        return self.run_installer(
            *self.install_args(), *extra, DUNE_BASE_URL=f"file://{self.release}", **env
        )

    def test_it_publishes_the_root_and_prints_the_url_that_works(self) -> None:
        self.set_tailscale(logged_in=True, dns="dune.example.ts.net.")
        done = self.install()
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertIn("serve --bg http://127.0.0.1:8788", self.serve_calls())
        self.assertIn("Open /setup at the host address below", done.stdout)
        self.assertNotIn("?code=", done.stdout)
        self.assertEqual(done.stdout.strip().splitlines()[-1],
                         "Reachable at https://dune.example.ts.net/ from your tailnet.")

        env_file = (self.root / "conf" / "duned.env").read_text(encoding="utf-8")
        self.assertIn("DUNED_PUBLIC_HOST=dune.example.ts.net", env_file,
                      "the advertised address must be reachable by other devices")

    def test_it_prints_account_setup_without_invoking_pair(self) -> None:
        self.set_tailscale(logged_in=True)
        pair_log = self.root / "pair.log"
        done = self.install(PAIR_LOG=str(pair_log))
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertFalse(pair_log.exists())
        state = self.root / "run" / "state"
        binary = self.root / "run" / "opt" / "bin" / "duned"
        self.assertIn(f"DUNED_HOME='{state}' '{binary}' user add <name>", done.stdout)

    def test_a_public_host_the_owner_chose_earlier_survives_the_upgrade(self) -> None:
        self.set_tailscale(logged_in=True)
        conf = self.root / "conf"
        conf.mkdir(parents=True, exist_ok=True)
        (conf / "duned.env").write_text("DUNED_PUBLIC_HOST=chosen.example.ts.net\n",
                                          encoding="utf-8")
        done = self.install()
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertIn("DUNED_PUBLIC_HOST=chosen.example.ts.net",
                      (conf / "duned.env").read_text(encoding="utf-8"))
        self.assertIn("configured app address: https://chosen.example.ts.net", done.stdout)
        self.assertIn("Existing accounts can sign in directly.", done.stdout)

    def test_an_already_published_root_is_left_alone_and_says_so(self) -> None:
        self.set_tailscale(
            logged_in=True,
            serve='{"TCP":{"443":{"HTTPS":true}},"Web":{"dune.example.ts.net:443":'
                  '{"Handlers":{"/":{"Proxy":"http://127.0.0.1:8788"}}}}}',
        )
        done = self.install()
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertIn("the root already publishes http://127.0.0.1:8788", done.stdout)
        self.assertFalse([c for c in self.serve_calls() if " --bg " in f" {c} "],
                         "publishing twice is not idempotent if it re-runs serve")

    def test_a_foreign_root_is_named_and_not_clobbered(self) -> None:
        self.set_tailscale(
            logged_in=True,
            serve='{"TCP":{"443":{"HTTPS":true}},"Web":{"dune.example.ts.net:443":'
                  '{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}',
        )
        done = self.install()
        self.assertEqual(done.returncode, 0, "an install must not fail over someone else's root")
        self.assertIn("already points at http://127.0.0.1:3000", done.stderr)
        self.assertIn("tailscale serve --https=8443 http://127.0.0.1:8788", done.stdout)
        self.assertIn("belongs to http://127.0.0.1:3000", done.stdout)
        self.assertFalse([c for c in self.serve_calls() if c.startswith("serve --bg")],
                         "the installer published over another service's root")
        self.assertTrue((self.root / "run" / "opt" / "bin" / "duned").is_file(),
                        "the rest of the install must still be complete")

    def test_no_serve_skips_publishing_entirely(self) -> None:
        self.set_tailscale(logged_in=True)
        done = self.install("--no-serve")
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertEqual(self.serve_calls(), [], "--no-serve must not touch tailscale")
        self.assertIn("serve: skipped (--no-serve)", done.stdout)
        self.assertIn("tailscale serve --bg http://127.0.0.1:8788", done.stdout,
                      "the skipped branch still has to say how to publish later")

    def test_the_environment_variable_skips_it_too(self) -> None:
        self.set_tailscale(logged_in=True)
        done = self.install(DUNE_SERVE="no")
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertEqual(self.serve_calls(), [])

    def test_no_tailscale_installs_and_names_the_command_for_later(self) -> None:
        done = self.install(DUNE_TAILSCALE=str(self.root / "missing" / "tailscale"))
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertIn("no tailscale on this host", done.stdout)
        self.assertIn("tailscale serve --bg http://127.0.0.1:8788", done.stdout)
        self.assertIn("on this host only", done.stdout.strip().splitlines()[-1])
        self.assertTrue((self.root / "run" / "opt" / "bin" / "duned").is_file())

    def test_a_logged_out_node_installs_and_says_to_log_in_first(self) -> None:
        self.set_tailscale(logged_in=False)
        done = self.install()
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertIn("NeedsLogin", done.stdout)
        self.assertIn("tailscale up", done.stdout)
        self.assertEqual(self.serve_calls(), ["status --json"])

    def test_a_refused_serve_says_what_to_run(self) -> None:
        self.set_tailscale(logged_in=True, serve_exit=1)
        done = self.install()
        self.assertEqual(done.returncode, 0, done.stderr + done.stdout)
        self.assertIn("did not succeed", done.stderr)
        self.assertIn("tailscale serve --bg http://127.0.0.1:8788", done.stdout)


class TheDocsDescribeThisHost(unittest.TestCase):
    def setUp(self) -> None:
        self.install_doc = (ROOT / "docs" / "INSTALL.md").read_text(encoding="utf-8")

    def test_the_ports_are_the_ones_the_binary_binds(self) -> None:
        self.assertIn("8788", self.install_doc)
        self.assertIn("8790", self.install_doc)
        self.assertIn("never publish this one", self.install_doc.lower())

    def test_the_token_and_its_permissions_are_documented(self) -> None:
        # The docs worker owns the prose; the contract here is that the token and its mode
        # are stated, whichever state directory the page names.
        self.assertIn("local.token", self.install_doc)
        self.assertIn("0600", self.install_doc)

    def test_both_install_paths_are_documented(self) -> None:
        self.assertIn("--from-source", self.install_doc)
        self.assertIn("SHA256SUMS", self.install_doc)
        self.assertIn("checksum", self.install_doc.lower())

    def test_the_three_requirements_are_stated(self) -> None:
        self.assertIn("run as the service account", self.install_doc)
        self.assertIn("State is one directory", self.install_doc)
        self.assertIn("no public port", self.install_doc)

    def test_it_says_how_to_verify_and_uninstall(self) -> None:
        self.assertIn("/v1/health", self.install_doc)
        self.assertIn("--uninstall", self.install_doc)
        self.assertIn("--purge", self.install_doc)

    def test_no_doc_hands_the_reader_the_serve_command_as_a_step(self) -> None:
        # The installer publishes now, so `tailscale serve --bg http://127.0.0.1:8788` must read as
        # the no-tailscale / declined case, never as the step after installing.
        serve = "tailscale serve --bg http://127.0.0.1:8788"
        for name in ("docs/INSTALL.md", "docs/PREREQUISITES.md", "README.md"):
            text = (ROOT / name).read_text(encoding="utf-8")
            self.assertLessEqual(text.count(serve), 1,
                                 f"{name} still tells the reader to publish by hand")
        pre = (ROOT / "docs" / "PREREQUISITES.md").read_text(encoding="utf-8")
        self.assertIn("no `tailscale` on the host", pre)
        self.assertIn("publishes", pre)


class NoLiveDocPointsAtTheOldBridge(unittest.TestCase):
    """Guidance a person or agent would follow today must not send them to the removed service."""

    DOCS = [
        "README.md",
        "llms.txt",
        "docs/INSTALL.md",
        "docs/FOR-AGENTS.md",
        "docs/TROUBLESHOOTING.md",
        "docs/APPS.md",
        "docs/ARCHITECTURE.md",
        "setup/SKILL.md",
    ]

    def test_no_install_instructions_name_the_retired_service(self) -> None:
        banned = ["dune-bridge", "/opt/dune/venv", "dune pair", "dune doctor", "dune logs"]
        offenders = []
        for name in self.DOCS:
            text = (ROOT / name).read_text(encoding="utf-8")
            for phrase in banned:
                if phrase in text:
                    offenders.append(f"{name}: {phrase}")
        self.assertEqual(offenders, [])

    def test_the_one_line_install_is_the_same_everywhere_that_quotes_it(self) -> None:
        readme = (ROOT / "README.md").read_text(encoding="utf-8")
        self.assertIn("(docs/INSTALL.md)", readme)
        install_doc = (ROOT / "docs" / "INSTALL.md").read_text(encoding="utf-8")
        self.assertIn("releases/latest/download/install.sh | sudo sh", install_doc)
        self.assertIn("sudo sh", (ROOT / "setup" / "SKILL.md").read_text(encoding="utf-8"))


class TheReleaseWorkflowPublishesThoseAssets(unittest.TestCase):
    def test_it_runs_on_the_duned_tag_series(self) -> None:
        # duned has its own tag series so a host-service release does not collide with an app
        # release. The publish step must accept the same prefix as the trigger: it validates the tag
        # name in a `case` before anything is uploaded, so a workflow that triggers on `duned-v*`
        # while validating `v*` builds all four binaries and then publishes none of them.
        self.assertIn('tags: ["duned-v*"]', WORKFLOW)
        self.assertIn("duned-v*)", WORKFLOW)

    def test_publish_packages_the_same_ref_as_the_binaries(self) -> None:
        import yaml

        jobs = yaml.safe_load(WORKFLOW)["jobs"]
        checkout_refs = {}
        for name in ("build", "publish"):
            checkout = next(
                step for step in jobs[name]["steps"]
                if step.get("uses", "").startswith("actions/checkout@")
            )
            checkout_refs[name] = checkout.get("with", {}).get("ref")
        self.assertIsNotNone(checkout_refs["build"])
        self.assertEqual(checkout_refs["publish"], checkout_refs["build"])

    def test_it_builds_all_four_targets(self) -> None:
        for asset in ASSETS:
            self.assertIn(f"asset: {asset}", WORKFLOW, f"{asset} is not built")
        for target in (
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "aarch64-apple-darwin",
            "x86_64-apple-darwin",
        ):
            self.assertIn(target, WORKFLOW)

    def test_linux_aarch64_builds_natively_on_its_own_runner(self) -> None:
        # The aarch64 artifact is compiled on GitHub's native arm64 runner, and
        # x86_64 on the X64 one: no cross gcc and no linker override, so the C in the
        # bundled SQLite is built by the architecture that runs it. Still no `cross`/`zigbuild`.
        self.assertIn("runs_on: ubuntu-24.04-arm", WORKFLOW)
        self.assertIn("runs_on: ubuntu-latest", WORKFLOW)
        self.assertNotIn("gcc-aarch64-linux-gnu", WORKFLOW)
        self.assertNotIn("CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER", WORKFLOW)
        self.assertNotIn("cargo install cargo-zigbuild", WORKFLOW)
        self.assertNotIn("cargo install cross", WORKFLOW)

    def test_it_publishes_a_checksum_file_and_the_installer(self) -> None:
        self.assertIn("SHA256SUMS", WORKFLOW)
        self.assertIn("sha256sum duned-*", WORKFLOW)
        self.assertIn("install -m 0644 setup/install.sh dist/install.sh", WORKFLOW)
        self.assertIn("dune-genui-plugin.tar.gz", WORKFLOW)

    def test_the_publish_job_may_write_a_release(self) -> None:
        self.assertIn("contents: write", WORKFLOW)

    def test_no_marketplace_action_builds_the_binary(self) -> None:
        for line in WORKFLOW.splitlines():
            if line.strip().startswith("uses:"):
                self.assertRegex(line, r"uses: actions/(checkout|upload-artifact|download-artifact)@",
                                 f"unexpected third-party action: {line.strip()}")

    def test_every_upload_declares_a_short_retention(self) -> None:
        blocks = WORKFLOW.split("uses: actions/upload-artifact")[1:]
        self.assertTrue(blocks)
        for block in blocks:
            self.assertRegex(block[:500], r"retention-days: [1-7]\b")


class TheDeployUnitsMatchWhatIsInstalled(unittest.TestCase):
    def test_the_shipped_unit_points_at_the_installed_paths(self) -> None:
        unit = (ROOT / "deploy" / "duned.service").read_text(encoding="utf-8")
        self.assertIn("ExecStart=/opt/dune/bin/duned", unit)
        self.assertIn("EnvironmentFile=-/etc/dune/duned.env", unit)
        self.assertIn("ReadWritePaths=/var/lib/duned", unit)

    def test_the_installer_writes_that_same_shape(self) -> None:
        self.assertIn('BIN="$PREFIX/bin/$BIN_NAME"', INSTALL)
        self.assertIn("EnvironmentFile=-$CONF/duned.env", INSTALL)
        self.assertIn("ReadWritePaths=$STATE", INSTALL)

    def test_the_launchd_plist_points_at_the_installed_paths(self) -> None:
        plist = (ROOT / "deploy" / "com.duned.plist").read_text(encoding="utf-8")
        self.assertIn("/opt/dune/bin/duned", plist)
        self.assertIn("/var/lib/duned", plist)

class TheScriptIsSyntacticallyValid(unittest.TestCase):
    def test_sh_parses_it(self) -> None:
        done = subprocess.run(["sh", "-n", str(INSTALLER)], capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)

    def test_help_lists_every_documented_flag(self) -> None:
        done = subprocess.run(["sh", str(INSTALLER), "--help"], capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        for flag in ("--from-source", "--prefix", "--state-dir", "--uninstall", "--no-serve"):
            self.assertIn(flag, done.stdout)

    @unittest.skipUnless(shutil.which("shellcheck"), "shellcheck is not installed")
    def test_shellcheck_is_clean_at_warning_level(self) -> None:
        done = subprocess.run(
            ["shellcheck", "-S", "warning", str(INSTALLER)],
            capture_output=True, text=True,
        )
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)


if __name__ == "__main__":
    unittest.main()
