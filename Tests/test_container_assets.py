"""The container assets have to stay installable, and nothing else in this suite looks at them.

Why these assertions and not "does it build": a Docker build needs a daemon, a registry and minutes,
which is exactly what a unit suite cannot promise. What CAN be asserted cheaply is the set of
properties whose absence has a specific, known failure — an image nobody can stop with `docker stop`,
an image that runs as root, a port that is no longer published, an arm64 tag that quietly stops being
built, a doc that only describes the machine the author had. Those are the lines below.

The one thing that cannot be asserted from text — that the runtime image really carries no Python and
no Node — is a real check, run against a real image, and skipped when there is none. Set
`DUNEBOT_DOCKER_IMAGE` (slim) and/or `DUNEBOT_DOCKER_IMAGE_FULL` to run it:

    docker build -f deploy/docker/Dockerfile      -t dunebot:slim .
    docker build -f deploy/docker/Dockerfile.full -t dunebot:full .
    DUNEBOT_DOCKER_IMAGE=dunebot:slim \
    DUNEBOT_DOCKER_IMAGE_FULL=dunebot:full python3 -m pytest Tests/test_container_assets.py -q
"""

from __future__ import annotations

import io
import os
import re
import shutil
import subprocess
import tarfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCKER_DIR = ROOT / "deploy" / "docker"
SLIMFILE = DOCKER_DIR / "Dockerfile"
FULLFILE = DOCKER_DIR / "Dockerfile.full"
COMPOSE = DOCKER_DIR / "compose.yaml"
WORKFLOW = ROOT / ".github" / "workflows" / "container.yml"
DOCS = DOCKER_DIR / "README.md"
ROOT_README = ROOT / "README.md"


def read(path: Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def final_stage(text: str) -> str:
    """The last `FROM …` block: the runtime image, which is what an operator actually runs."""
    lines = text.splitlines()
    starts = [i for i, line in enumerate(lines) if line.strip().upper().startswith("FROM ")]
    assert starts, "no FROM in the Dockerfile"
    return "\n".join(lines[starts[-1]:])


def instructions(path: Path) -> str:
    """A Dockerfile's *instructions*: comments stripped, because a comment saying "no python3" is
    the opposite of a problem, and a grep that cannot tell the difference punishes the explanation."""
    return "\n".join(
        line for line in read(path).splitlines() if not line.lstrip().startswith("#")
    )


class SlimImage(unittest.TestCase):
    """`deploy/docker/Dockerfile` — duned alone, on a static base."""

    def setUp(self) -> None:
        self.text = read(SLIMFILE)
        self.runtime = final_stage(self.text)

    def test_it_has_a_healthcheck_that_needs_no_shell(self) -> None:
        # The runtime is distroless/static: no shell, so the probe must be the binary itself, and
        # `duned healthcheck` is what main.rs wires up for exactly that.
        self.assertIn("HEALTHCHECK", self.runtime, "the image lost its HEALTHCHECK")
        self.assertRegex(self.runtime, r'HEALTHCHECK[^\n]*\n?[^\n]*duned"?,\s*"healthcheck',
                          "the HEALTHCHECK must run `duned healthcheck`, not a shell script")

    def test_it_exposes_the_service_port(self) -> None:
        self.assertRegex(self.runtime, r"(?m)^EXPOSE\s+8788\b", "EXPOSE 8788 is gone")

    def test_it_runs_as_non_root(self) -> None:
        users = re.findall(r"(?m)^USER\s+(\S+)", self.runtime)
        self.assertTrue(users, "no USER: the container would run as root")
        user = users[-1]
        self.assertNotIn(user.lower(), {"root", "0", "0:0"}, f"running as {user}")

    def test_state_is_a_volume_at_slash_data(self) -> None:
        self.assertRegex(self.runtime, r'VOLUME\s+\[?"?/data"?\]?', "VOLUME /data is gone")
        self.assertRegex(self.runtime, r"(?m)^ENV\b[^\n]*DUNE_HOME=/data", "DUNE_HOME=/data is gone")

    def test_the_entrypoint_runs_the_service(self) -> None:
        self.assertRegex(self.runtime, r'ENTRYPOINT\s+\[[^\]]*"serve"',
                          "ENTRYPOINT should run `duned serve`")

    def test_it_is_a_static_musl_build_on_a_distroless_base(self) -> None:
        self.assertIn("distroless/static", self.runtime, "the runtime base is no longer static")
        self.assertIn("rust:1-alpine", self.text, "the builder is no longer a musl (alpine) builder")
        self.assertIn("strip=symbols", self.text, "the binary is no longer stripped")

    def test_oci_labels_are_present(self) -> None:
        for key in [
            "org.opencontainers.image.title",
            "org.opencontainers.image.source",
            "org.opencontainers.image.version",
            "org.opencontainers.image.licenses",
        ]:
            self.assertIn(key, self.runtime, f"missing OCI label {key}")

    def test_the_architecture_is_a_build_argument_not_a_fixed_platform(self) -> None:
        self.assertIn("ARG TARGETARCH", self.text, "TARGETARCH is no longer declared")
        self.assertNotRegex(self.text, r"(?m)^FROM\s+--platform=linux/(amd64|arm64)",
                            "a hard-coded --platform defeats one file for both architectures")

    def test_nothing_installs_python_or_node(self) -> None:
        # The owner's rule: Rust end to end. No Python, no Node, not even as a "just for the probe".
        code = instructions(SLIMFILE)
        for needle in ["python3", "python-slim", "pip install", "npm ", "npm@", "node:", "nodejs"]:
            self.assertFalse(needle in code, f"the slim image must not involve {needle!r}")


class FullImage(unittest.TestCase):
    """`deploy/docker/Dockerfile.full` — the same daemon plus a pinned harness."""

    def setUp(self) -> None:
        self.text = read(FULLFILE)
        self.runtime = final_stage(self.text)

    def test_the_harness_is_pinned_and_verified(self) -> None:
        self.assertRegex(self.text, r"ARG OPENCODE_VERSION=\d+\.\d+\.\d+",
                         "opencode must be pinned to a version, not `latest`")
        self.assertRegex(self.text, r"OPENCODE_SHA256_\w+=[0-9a-f]{64}",
                         "the harness download must be checksum-pinned")
        self.assertIn("sha256sum -c", self.text, "the checksum is not actually checked")
        self.assertIn("opencode-linux-${arch}-musl.tar.gz", self.text,
                      "the musl harness artifact is what a musl image can run")

    def test_it_still_has_the_same_runtime_contract(self) -> None:
        for pattern, why in [
            (r"(?m)^EXPOSE\s+8788\b", "EXPOSE 8788"),
            (r'VOLUME\s+\[?"?/data"?\]?', "VOLUME /data"),
            (r"(?m)^USER\s+(?!root)\S+", "a non-root USER"),
        ]:
            self.assertRegex(self.runtime, pattern, f"the full image lost {why}")
        self.assertIn("HEALTHCHECK", self.runtime)
        self.assertIn("tini", self.runtime, "tini is what reaps the harness child as PID 1")

    def test_the_second_harness_is_pinned_and_verified_too(self) -> None:
        # `omp` (Oh My Pi) ships as one compiled release binary with its runtime embedded, so it is
        # baked exactly like opencode: a pinned version, a checksum that is actually checked, and one
        # run at build time so a bad download fails the build rather than the first bot turn.
        self.assertRegex(self.text, r"ARG OMP_VERSION=\d+\.\d+\.\d+",
                         "omp must be pinned to a version, not `latest`")
        self.assertRegex(self.text, r"OMP_SHA256_X64=[0-9a-f]{64}",
                         "the omp download must be checksum-pinned")
        self.assertIn("omp-linux-musl-${arch}", self.text,
                      "the musl standalone binary is what this image can run — the npm package's "
                      "native addon is glibc-only")
        self.assertIn('echo "${sha}  omp" | sha256sum -c -', self.text)
        self.assertIn("/harness/bin/omp --version", self.text,
                      "the binary is run during the build, like opencode's")
        self.assertIn("COPY --from=harness /harness/bin/omp /usr/local/bin/omp", self.text)

    def test_the_codex_shims_are_links_into_their_packages_not_copies(self) -> None:
        """A `COPY` of npm's bin shim is what broke Codex in the runtime image — measured.

        npm installs `/usr/local/bin/codex` as a symlink to
        `../lib/node_modules/@openai/codex/bin/codex.js`. `COPY` *dereferences* symlinks, so the
        runtime image got a copy in `/usr/local/bin`, and that copy resolved its optional platform
        package (`@openai/codex-linux-x64`) from `/usr/local/bin` — where there is no `node_modules`
        — and died with "Missing optional dependency @openai/codex-linux-x64", with the 429 MB
        package sitting right there in the image. The shim must be a link into the package it
        belongs to, and the stage must say so with a probe of its own wiring.
        """
        code = instructions(FULLFILE)
        for shim, target in [
            ("codex", "../lib/node_modules/@openai/codex/bin/codex.js"),
            ("codex-acp", "../lib/node_modules/@agentclientprotocol/codex-acp/dist/index.js"),
        ]:
            self.assertIn(f"ln -s {target} /usr/local/bin/{shim}", code,
                          f"the {shim} shim is not linked to its package")
            self.assertNotRegex(code, rf"(?m)^COPY --from=codex /usr/local/bin/{shim}\b",
                                f"copying {shim} dereferences npm's symlink and breaks resolution")

        # …and the arrangement is proven at build time: a shim that cannot find its platform package
        # fails the build, instead of the owner's login printing "no link or code".
        runtime = code.split("FROM alpine:3.22\n", 1)[1]
        self.assertIn("codex --version", runtime, "the runtime stage never probes codex")
        self.assertIn("codex-acp --version", runtime, "the runtime stage never probes codex-acp")
        self.assertLess(runtime.index("ln -s ../lib/node_modules/@openai/codex"),
                        runtime.index("codex --version"),
                        "the probe runs before the shim exists")
        # The platform package is an npm optional dependency of the wrapper; a wrapper without it
        # cannot run at all, so the two-stage install has to keep it.
        self.assertIn('"@openai/codex@${CODEX_VERSION}"', code)
        self.assertIn('"@agentclientprotocol/codex-acp@${CODEX_ACP_VERSION}"', code)

    def test_npm_never_reaches_the_runtime(self) -> None:
        """Node is in the full image for one reason: the two npm *packages* that are harnesses.

        `codex` and `codex-acp` are npm packages, so the full image copies the Node binary and the
        two global packages out of a build stage. Everything that *installs* stays in that stage —
        npm never reaches the runtime, and the slim image has no Node at all.

        The interpreter rule is narrower than it looks: `python3` and `pip` **are** installed, for the
        bot's own scripts, which is the same reason Node is here
        (`Tests/test_runtime_ships_python_for_the_bot.py` pins that). What must never appear is a
        second installer for the *image* — npm, a python build toolchain, a package-manager step.
        """
        code = instructions(FULLFILE)
        self.assertIn("FROM node:24-alpine AS codex", code)
        self.assertIn("--from=codex", code)
        runtime = code.split("FROM alpine:3.22\n", 1)[1]
        for needle in ["npm install", "npm@", "nodejs", "python-slim", "pip install", "gcc", "musl-dev"]:
            self.assertFalse(needle in runtime,
                             f"the runtime stage must not involve {needle!r}")


class Compose(unittest.TestCase):
    def setUp(self) -> None:
        self.text = read(COMPOSE)

    def test_it_publishes_the_service_port(self) -> None:
        self.assertRegex(self.text, r"(?m)^\s*-\s*\"?[\d.*$}{:-]*:8788\"?\s*$",
                         "compose no longer publishes 8788 — `docker compose up` would be unreachable")

    def test_it_has_restart_a_volume_and_a_healthcheck(self) -> None:
        self.assertRegex(self.text, r"(?m)^\s*restart:\s*(unless-stopped|always|on-failure)",
                         "no restart policy")
        self.assertRegex(self.text, r"(?m)^\s*-\s*\S+:?/?data\b|duned-data:/data",
                         "no volume for /data: state would vanish with the container")
        self.assertIn("healthcheck:", self.text, "compose has no healthcheck block")
        self.assertRegex(self.text, r"duned\"?,\s*\"healthcheck\"", "the healthcheck is not the binary's")

    def test_it_builds_from_the_repository_root(self) -> None:
        self.assertIn("context: ../..", self.text,
                      "the build context must be the repo root; the Dockerfile copies duned/…")

    def test_the_full_tag_is_documented(self) -> None:
        self.assertIn("Dockerfile.full", self.text, "compose no longer mentions the full tag")


class Workflow(unittest.TestCase):
    def setUp(self) -> None:
        self.text = read(WORKFLOW)

    def test_it_builds_both_architectures(self) -> None:
        self.assertRegex(self.text, r"linux/amd64", "amd64 is no longer built")
        self.assertRegex(self.text, r"linux/arm64", "arm64 is no longer built")

    def test_it_uses_buildx_with_qemu_and_a_cache(self) -> None:
        self.assertIn("docker/setup-buildx-action", self.text)
        self.assertIn("docker/setup-qemu-action", self.text,
                      "without QEMU the arm64 stage cannot run its own steps")
        self.assertIn("cache-from: type=gha", self.text, "no layer cache: every build starts cold")
        self.assertIn("cache-to: type=gha", self.text)

    def test_it_pushes_to_ghcr_on_release_tags(self) -> None:
        # A push to `main` does not start a build any more: the same Dockerfiles are built on the host
        # that runs them, and the runner that mail-reported failures every push was not the gate. A
        # tag still publishes an image, because an image is an installable artifact.
        self.assertIn("ghcr.io", self.text)
        self.assertIn("duned-v*", self.text, "a release tag no longer builds an image")
        self.assertNotRegex(self.text, r"(?m)^\s+branches:\s*\[main\]\s*$",
                            "a push to main still starts an image build")
        self.assertIn("docker/login-action", self.text, "no registry login, so the push cannot work")
        self.assertIn("push:", self.text)

    def test_it_publishes_the_tag_names_the_docs_promise(self) -> None:
        for tag in ["latest", "slim", "full"]:
            self.assertIn(f"${{image}}:{tag}", self.text, f"tag `{tag}` is no longer published")
        self.assertRegex(self.text, r"\$\{image\}:\$\{version\}", "the version tag is gone")


class Docs(unittest.TestCase):
    def setUp(self) -> None:
        self.text = read(DOCS)

    def test_it_states_both_architectures(self) -> None:
        self.assertIn("amd64", self.text, "the docs no longer name amd64")
        self.assertIn("arm64", self.text, "the docs no longer name arm64")

    def test_it_covers_all_three_host_platforms(self) -> None:
        for host in ["macOS", "Windows", "Linux"]:
            self.assertIn(host, self.text, f"the install table no longer covers {host}")

    def test_it_says_where_state_lives_and_how_to_back_it_up(self) -> None:
        self.assertIn("/data", self.text)
        self.assertIn("bridge.db", self.text, "the state directory's contents are no longer listed")
        self.assertRegex(self.text, r"(?i)back ?up", "no backup instructions")

    def test_it_explains_pairing_and_adding_a_harness(self) -> None:
        self.assertIn("duned pair", self.text, "no pairing instructions")
        self.assertRegex(self.text, r"(?i)adding a harness", "no harness instructions")

    def test_it_is_linked_from_the_top_level_readme(self) -> None:
        self.assertIn("deploy/docker", read(ROOT_README),
                      "the root README never points at the container install")


@unittest.skipUnless(shutil.which("docker"), "no docker on this machine")
class RuntimeImage(unittest.TestCase):
    """Real checks against real images, when the environment names some. Skipped otherwise."""

    def _run(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["docker", "run", "--rm", *args], capture_output=True, text=True, timeout=180
        )

    def test_the_slim_image_is_static_and_has_no_python_or_node(self) -> None:
        image = os.environ.get("DUNEBOT_DOCKER_IMAGE")
        if not image:
            self.skipTest("set DUNEBOT_DOCKER_IMAGE to a built slim image")
        version = self._run("--entrypoint", "/usr/local/bin/duned", image, "--version")
        self.assertEqual(version.returncode, 0, version.stderr)
        self.assertRegex(version.stdout, r"^duned \d+\.\d+\.\d+", version.stdout)

        # No shell at all is the strongest form of "no python, no node": there is nothing to run them
        # with. Assert the shell is absent *and* the filesystem carries no interpreter.
        shell = self._run("--entrypoint", "/bin/sh", image, "-c", "true")
        self.assertNotEqual(shell.returncode, 0, "a shell appeared in the slim image")

        created = subprocess.run(
            ["docker", "create", "--name", "dunebot-asset-probe", image],
            capture_output=True, text=True, timeout=120,
        )
        self.assertEqual(created.returncode, 0, created.stderr)
        try:
            exported = subprocess.run(
                ["docker", "export", "dunebot-asset-probe"],
                capture_output=True, timeout=300,
            )
            names = tarfile.open(fileobj=io.BytesIO(exported.stdout)).getnames()
            interpreters = [
                name for name in names
                if re.fullmatch(r"(?:\./)?(?:usr/)?(?:local/)?bin/(?:python3?(?:\.\d+)?|node|nodejs)", name)
            ]
            self.assertEqual(interpreters, [], f"interpreters in the image: {interpreters}")
        finally:
            subprocess.run(["docker", "rm", "-f", "dunebot-asset-probe"],
                           capture_output=True, timeout=60)

    def test_the_full_image_has_no_python_or_node_but_does_have_the_harness(self) -> None:
        image = os.environ.get("DUNEBOT_DOCKER_IMAGE_FULL")
        if not image:
            self.skipTest("set DUNEBOT_DOCKER_IMAGE_FULL to a built full image")
        found = self._run("--entrypoint", "sh", image,
                          "-c", "command -v python3 node python; exit 0")
        self.assertEqual(found.stdout.strip(), "", f"interpreters found: {found.stdout!r}")
        harness = self._run("--entrypoint", "/usr/local/bin/opencode", image, "--version")
        self.assertEqual(harness.returncode, 0, harness.stderr)
        # The second harness answers the same check the driver's install state asks.
        second = self._run("--entrypoint", "/usr/local/bin/omp", image, "--version")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertIn("omp/", second.stdout, "`omp --version` prints its version and nothing else")


if __name__ == "__main__":
    unittest.main()
