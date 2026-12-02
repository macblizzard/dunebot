"""The desktop sidecar: pinned, token-gated, Rust-only, and additive.

`desktopd` is a second binary of the `duned` crate and a second image. Each of those is a decision
that can rot in a specific way, and this file fails on each:

* **The pin drifts.** `agent-desktop` is somebody else's release binary. Its version is one `ARG`,
  its tag in `docker-compose.desktop.yml` must name that same version, and every download must be
  sha256-verified — an unpinned `curl … | tar xz` would make "which tree did the bot see" depend on
  the day the image was built.
* **The image grows an interpreter.** The Rust-first rule (`docs/RUST-FIRST.md`) is about the
  runtime path, and this image is on it. A `node`, `python` or `pip` install line here would be a
  script a model could run against a real screen; the package list is read and refused.
* **The gate is dropped.** Every route of `desktopd` — `/health` included — must go through the
  bearer middleware, and `DESKTOPD_TOKEN` must be required (no default, no "open on loopback"
  escape hatch): the daemon binds `0.0.0.0` because its caller is another container.
* **The 503 path is lost.** On a host with no sidecar (`DUNED_DESKTOP_URL` unset) every route must
  answer `503 desktop_unavailable` naming the variable. This is the standalone container's
  behaviour today, so it is the one that must never regress into a connection error.
* **The old display path is edited.** The sidecar is additive: `duned/src/desktop.rs` and
  `display_host.rs` keep their Xvfb, and this module must not reach into them.

What this cannot see: whether the pinned URL still serves that artifact (the image build verifies
the sha256), whether Chromium's accessibility works on a future bookworm (the probe does), and
whether the token compose passes is a strong one (the compose file says `openssl rand -hex 24`).
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]

DOCKERFILE = ROOT / "deploy" / "docker" / "Dockerfile.desktop"
COMPOSE = ROOT / "deploy" / "docker" / "docker-compose.desktop.yml"
#: The sidecar's module tree: a second `[[bin]]` of the one daemon crate, not a crate of its own.
DESKTOPD = ROOT / "duned" / "src" / "bin" / "desktopd"
MANIFEST = ROOT / "duned" / "Cargo.toml"
SIDECAR = ROOT / "duned" / "src" / "desktop_sidecar.rs"
DUNED_MAIN = ROOT / "duned" / "src" / "main.rs"
DOC = ROOT / "docs" / "DESKTOP-SIDECAR.md"

#: The image, as both the Dockerfile's comment and the compose file must spell it.
IMAGE = "dunebot-desktop"

#: Anything that means an interpreter was installed into the desktop image.
INTERPRETERS = ("node", "nodejs", "npm", "npx", "python", "python3", "python3-minimal", "pip",
                "ruby", "perl", "php", "java", "openjdk", "deno", "bun")

#: The verbs `POST /act` maps. Four, and the CLI's own names — not a second vocabulary.
ACTIONS = ("click", "set-value", "focus", "select")


def text(path: pathlib.Path) -> str:
    if not path.exists():
        raise AssertionError(f"{path.relative_to(ROOT)} is gone")
    return path.read_text(encoding="utf-8")


def dockerfile_version() -> str:
    match = re.search(r"^ARG AGENT_DESKTOP_VERSION=([0-9][0-9.]*)$", text(DOCKERFILE), re.M)
    if match is None:
        raise AssertionError(
            "Dockerfile.desktop has no `ARG AGENT_DESKTOP_VERSION=x.y.z`. The pin is the release "
            "this whole image exists to run; a digest-only pin is not a version a person can name."
        )
    return match.group(1)


def service_block(name: str) -> str:
    """The text of one compose service, from its key to the next top-level key."""
    lines = text(COMPOSE).splitlines()
    start = None
    for index, line in enumerate(lines):
        if line.strip() == f"{name}:" and line.startswith("  ") and not line.startswith("    "):
            start = index
            break
    if start is None:
        raise AssertionError(f"{COMPOSE.name} has no `{name}` service")
    block: list[str] = []
    for line in lines[start + 1:]:
        if line and not line.startswith("    ") and not line.startswith("  #") and line.strip():
            break
        block.append(line)
    return "\n".join(block)


class ThePinIsOneNumber(unittest.TestCase):
    def test_the_release_is_pinned_in_the_dockerfile(self) -> None:
        version = dockerfile_version()
        self.assertRegex(version, r"^\d+\.\d+\.\d+$", "the pin must be a full x.y.z version")

    def test_the_compose_tag_names_the_same_release(self) -> None:
        version = dockerfile_version()
        blurb = text(COMPOSE)
        self.assertIn(
            f"{IMAGE}:{version}",
            blurb,
            "the compose image tag must name the agent-desktop release it pins — one number in two "
            "places, so an upgrade is one line in both",
        )
        self.assertIn(
            f'AGENT_DESKTOP_VERSION: "{version}"',
            blurb,
            "the compose build arg must pass the same version the Dockerfile defaults to",
        )

    def test_every_download_is_sha256_pinned(self) -> None:
        blurb = text(DOCKERFILE)
        self.assertIn("sha256sum -c -", blurb, "the tarball must be verified before it is unpacked")
        hashes = re.findall(r"sha256:([0-9a-f]{64})|_SHA256_[A-Z0-9]+=([0-9a-f]{64})", blurb)
        flat = [a or b for a, b in hashes]
        self.assertGreaterEqual(len(flat), 2, "one digest per architecture, as `Dockerfile.full` does")
        for digest in flat:
            self.assertEqual(len(digest), 64)

    def test_the_pinned_tarball_is_the_glibc_one(self) -> None:
        # The reason this image exists at all: no musl build of the tool is published. If somebody
        # switches the asset to musl "to save space", the sidecar stops being the thing that was
        # proven to work.
        blurb = text(DOCKERFILE)
        self.assertIn("unknown-linux-gnu", blurb)
        self.assertNotIn("unknown-linux-musl", blurb)


class TheImageHasNoInterpreter(unittest.TestCase):
    def test_no_interpreter_is_installed(self) -> None:
        blurb = text(DOCKERFILE)
        installed: list[str] = []
        for line in blurb.splitlines():
            stripped = line.strip()
            if stripped.startswith("#") or not stripped:
                continue
            if "apt-get install" in stripped or (installed and stripped.endswith("\\")):
                installed.append(stripped)
            elif installed and not stripped.startswith(("RUN", "FROM", "ARG", "ENV", "COPY")):
                installed.append(stripped)
        packages = " ".join(installed).lower()
        offenders = [name for name in INTERPRETERS if re.search(rf"\b{re.escape(name)}\b", packages)]
        self.assertEqual(
            offenders,
            [],
            f"the desktop image installs an interpreter ({', '.join(offenders)}). This image is on "
            "the runtime path: see docs/RUST-FIRST.md, and `desktopd` shells out to `agent-desktop` "
            "instead of installing a runtime to drive it.",
        )

    def test_no_installer_runs(self) -> None:
        blurb = text(DOCKERFILE)
        for forbidden in ("npm install", "yarn add", "pip install", "gem install", "cargo install"):
            self.assertNotIn(forbidden, blurb, f"{forbidden!r} has no place in a pinned image")

    def test_the_daemon_is_rust_only(self) -> None:
        offenders = [
            path.relative_to(ROOT).as_posix()
            for path in DESKTOPD.rglob("*")
            if path.is_file() and path.suffix != ".rs"
        ]
        self.assertEqual(
            offenders,
            [],
            "the sidecar's module tree holds a file that is not Rust: " + ", ".join(offenders),
        )
        expected = {"main.rs", "auth.rs", "exec.rs", "session.rs"}
        self.assertEqual(
            {path.name for path in DESKTOPD.glob("*.rs")},
            expected,
            "the sidecar's modules are exactly the entry point, the bearer, the CLI mapping and the "
            "session — a new file here is a new decision, and this line is where it gets recorded",
        )

    def test_the_sidecar_is_a_second_bin_of_the_one_daemon_crate(self) -> None:
        # `Tests/_daemon.py` refuses a second `Cargo.toml` at the repo root: the sidecar must be a
        # bin of `duned`, and this pins the wiring that makes it one.
        manifests = sorted(p.name for p in ROOT.iterdir() if (p / "Cargo.toml").is_file())
        self.assertEqual(manifests, ["duned"], "one daemon crate at the repo root, no more")
        manifest = text(MANIFEST)
        self.assertIn('name = "desktopd"', manifest)
        self.assertIn('path = "src/bin/desktopd/main.rs"', manifest)


class TheCliIsASubprocess(unittest.TestCase):
    def test_agent_desktop_is_not_a_crate_dependency(self) -> None:
        # The sidecar shells out to a pinned release binary; it must never become a library this
        # crate links, or "which tree did the bot see" would depend on a git rev or a patch.
        manifest = text(MANIFEST)
        dependencies = re.findall(r"^(\s*)([a-zA-Z0-9_-]+)\s*=", manifest, re.M)
        names = {name for _, name in dependencies}
        self.assertNotIn("agent-desktop", names)
        self.assertNotIn("desktop", names)
        for required in ("axum", "tokio", "serde_json", "reqwest"):
            self.assertIn(
                required,
                names,
                f"desktopd uses {required}; it must stay a dependency of the one crate",
            )

    def test_the_four_verbs_are_the_cli_verbs(self) -> None:
        blurb = text(DESKTOPD / "exec.rs")
        match = re.search(r"pub const ACTIONS: \[&str; (\d+)\] = \[(.*?)\];", blurb, re.S)
        if match is None:
            raise AssertionError("exec.rs lost its ACTIONS list")
        listed = tuple(re.findall(r'"([a-z-]+)"', match.group(2)))
        self.assertEqual(listed, ACTIONS)
        self.assertEqual(int(match.group(1)), len(ACTIONS))

    def test_an_unknown_action_is_refused_by_name(self) -> None:
        blurb = text(DESKTOPD / "exec.rs")
        self.assertIn('"unknown action {action:?}: this sidecar maps {}"', blurb)
        self.assertIn("ACTIONS.join", blurb)


class TheGateIsOnEveryRoute(unittest.TestCase):
    def test_every_route_goes_through_the_middleware(self) -> None:
        blurb = text(DESKTOPD / "main.rs")
        self.assertIn("middleware::from_fn_with_state(app.clone(), guard)", blurb)
        for route in ('"/health"', '"/start"', '"/apps"', '"/snapshot"', '"/act"', '"/screenshot"'):
            self.assertIn(route, blurb, f"{route} is not routed")
        count = len(re.findall(r"\.route\(", blurb))
        self.assertEqual(count, 6, "a route was added without the guard: it applies to the layer")

    def test_the_token_is_required_not_defaulted(self) -> None:
        blurb = text(DESKTOPD / "main.rs")
        self.assertIn('std::env::var(auth::TOKEN_ENV)', blurb)
        self.assertIn("refusing to start without a bearer", blurb)
        self.assertIn("ExitCode::FAILURE", blurb)
        self.assertIn("token.trim().len() < 16", blurb, "a short token must be refused, not warned about")

    def test_the_refusal_names_the_header(self) -> None:
        blurb = text(DESKTOPD / "auth.rs")
        self.assertIn("Authorization: Bearer $DESKTOPD_TOKEN", blurb)
        self.assertIn("WWW_AUTHENTICATE", text(DESKTOPD / "main.rs"))

    def test_the_compose_requires_the_token_for_both_services(self) -> None:
        blurb = text(COMPOSE)
        required = blurb.count("DESKTOPD_TOKEN: ${DESKTOPD_TOKEN:?")
        self.assertGreaterEqual(
            required,
            2,
            "both containers need the same bearer, and compose must refuse to start without it",
        )

    def test_the_daemon_binds_the_container_interface(self) -> None:
        self.assertIn('pub const BIND: &str = "0.0.0.0:8791";', text(DESKTOPD / "main.rs"))
        self.assertIn("EXPOSE 8791", text(DOCKERFILE))

    def test_the_desktop_port_is_not_published(self) -> None:
        block = service_block("dunebot-desktop")
        publishes = [
            line
            for line in block.splitlines()
            if line.strip().startswith("ports:") and not line.strip().startswith("#")
        ]
        self.assertEqual(
            publishes,
            [],
            "the desktop must not be published: it is reachable by service name from `dunebot` and "
            "from nothing else",
        )


class DunedRefusesWithANamedReason(unittest.TestCase):
    def test_the_503_is_named_and_explains_itself(self) -> None:
        blurb = text(SIDECAR)
        self.assertIn('pub const UNAVAILABLE: &str = "desktop_unavailable";', blurb)
        self.assertIn('pub const URL_ENV: &str = "DUNED_DESKTOP_URL";', blurb)
        self.assertIn("StatusCode::SERVICE_UNAVAILABLE", blurb)
        self.assertIn("docker-compose.desktop.yml", blurb)

    def test_the_routes_are_registered_on_the_bot(self) -> None:
        blurb = text(DUNED_MAIN)
        for suffix in ("health", "apps", "snapshot", "screenshot", "act"):
            self.assertIn(f'"/v1/bots/{{profile}}/desktop/{suffix}"', blurb, suffix)

    def test_the_sidecar_is_optional_at_boot(self) -> None:
        blurb = text(DUNED_MAIN)
        self.assertIn("desktop: match desktop_sidecar::Sidecar::from_env()", blurb)
        self.assertIn("Ok(None) => None", blurb)

    def test_the_existing_display_path_is_not_touched(self) -> None:
        blurb = text(SIDECAR)
        for module in ("crate::desktop::", "crate::display_host::", "crate::display_container::",
                       "crate::display::"):
            self.assertNotIn(
                module,
                blurb,
                "the sidecar is additive: it reaches the desktop over HTTP and must not grow a second "
                "path into the daemon's own display code",
            )

    def test_no_secret_is_written_into_the_repo(self) -> None:
        for path in (SIDECAR, DOCKERFILE, COMPOSE, DESKTOPD / "main.rs"):
            blurb = text(path)
            self.assertIsNone(
                re.search(r"Bearer [A-Za-z0-9_\-]{24,}", blurb),
                f"{path.relative_to(ROOT)} appears to carry a real bearer",
            )
            self.assertIsNone(
                re.search(r"DESKTOPD_TOKEN=(?!\$)['\"]?[A-Za-z0-9]{16,}", blurb),
                f"{path.relative_to(ROOT)} appears to carry a real token",
            )


class TheDocumentationIsHonest(unittest.TestCase):
    def test_the_doc_states_what_a_bot_cannot_do(self) -> None:
        blurb = text(DOC)
        self.assertIn("## What a bot cannot do yet", blurb)
        # The three limits the probe actually found, named where an operator reads them.
        for limit in ("set-value", "headed", "one browser"):
            self.assertIn(limit, blurb, f"the doc must state the {limit!r} limit the probe found")

    def test_the_doc_names_the_run_command(self) -> None:
        blurb = text(DOC)
        self.assertIn("docker-compose.desktop.yml", blurb)
        self.assertIn("DESKTOPD_TOKEN", blurb)


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
