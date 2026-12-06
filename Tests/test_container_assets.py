"""The container assets have to stay installable, and nothing else in this suite looks at them.

Why these assertions and not "does it build": a Docker build needs a daemon, a registry and minutes,
which is exactly what a unit suite cannot promise. What CAN be asserted cheaply is the set of
properties whose absence has a specific, known failure — an image nobody can stop with `docker stop`,
an image that runs as root, a port that is no longer published, an arm64 tag that quietly stops being
built, a doc that only describes the machine the author had. Those are the lines below.

The one thing that cannot be asserted from text — that the runtime image really carries the four
harnesses, the npm that updates the two npm ones, and no compiler — is a real check, run against a
real image, and skipped when there is none. Set `DUNEBOT_DOCKER_IMAGE` (slim) and/or
`DUNEBOT_DOCKER_IMAGE_FULL` to run it:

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


class TheHostCanReachTheOwnerLab(unittest.TestCase):
    """A bot asked to manage a lab machine must have the tool to do it.

    Keys are the operator's decision (they live on the volume at `/data/ssh`, 0600); the binary is
    the image's. A missing `curl` reads as a broken host to every harness that shells out to it.
    """

    def test_the_runtime_carries_ssh_and_its_neighbours(self) -> None:
        text = FULLFILE.read_text(encoding="utf-8")
        install = text[text.index("RUN apk add --no-cache tini bash"):]
        install = install[:install.index("\n\n")]
        for package in ("openssh-client-default", "rsync", "curl"):
            self.assertIn(package, install, f"{package} belongs in the runtime stage")

    def test_the_runtime_carries_the_timezone_database(self) -> None:
        """A named routine timezone needs `/usr/share/zoneinfo`.

        Without it a name like `Europe/Berlin` has no transitions to read, and the scheduler
        would silently run the job at the wrong UTC hour — the defect this image change closes.
        """
        text = FULLFILE.read_text(encoding="utf-8")
        install = text[text.index("RUN apk add --no-cache tini bash"):]
        install = install[:install.index("\n\n")]
        self.assertIn("tzdata", install, "tzdata belongs in the runtime stage")
        self.assertIn("cp /usr/share/zoneinfo/UTC /etc/localtime", install,
                      "the image's own clock is UTC, not the build host's")

    def test_no_key_is_baked_into_the_image(self) -> None:
        for name in ("id_rsa", "id_ed25519", "known_hosts", "/.ssh"):
            self.assertNotIn(name, FULLFILE.read_text(encoding="utf-8"),
                             "keys come from the volume, never from the build")

    def test_the_tailnet_is_a_sidecar_not_a_bundled_daemon(self) -> None:
        self.assertNotIn("apk add --no-cache tailscale", FULLFILE.read_text(encoding="utf-8"))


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

    def test_npm_reaches_the_runtime_for_harness_updates_and_nothing_else(self) -> None:
        """Node is in the full image for the npm *packages* that are harnesses, and npm with it.

        `codex` and `codex-acp` are npm packages, so the full image copies the Node binary and the
        global packages out of a build stage. Two of the four harnesses update with `npm install`
        into `/data/harness`, so the runtime also links the npm that travelled with that tree onto
        `PATH` — the alternative, `apk add npm`, would pull a second Node. What must never appear is
        a compiler or a build tool: npm fetches harness packages, nothing in the image is built with
        it, and the slim image has no Node and no npm at all.

        The interpreter rule is narrower than it looks: `python3` and `pip` **are** installed, for the
        bot's own scripts, which is the same reason Node is here
        (`Tests/test_runtime_ships_python_for_the_bot.py` pins that).
        """
        code = instructions(FULLFILE)
        self.assertIn("FROM node:24-alpine AS codex", code)
        self.assertIn("--from=codex", code)
        runtime = code.split("FROM alpine:3.22\n", 1)[1]
        self.assertIn("ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm", runtime,
                      "an npm harness cannot be updated on an image with no npm")
        self.assertIn("npm --version", runtime)
        for needle in ["apk add --no-cache npm", "nodejs", "python-slim", "pip install",
                       "gcc", "g++", "make", "rustc", "cargo", "musl-dev", "build-base",
                       "make install"]:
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

    def test_each_architecture_is_built_on_its_own_runner(self) -> None:
        """Native on both, and the manifest named afterwards.

        The workflow used to cross-build arm64 under QEMU on the amd64 runner: a `Dockerfile.full`
        arm64 stage emulated rustc and node for forty-plus minutes — for an image no host here runs
        — while the native ARM64 runner sat idle. There is one job per architecture now, each on the
        runner that matches it, nothing emulates, and a merge job names both.
        """
        self.assertIn("docker/setup-buildx-action", self.text)
        self.assertIn("cache-from: type=gha", self.text, "no layer cache: every build starts cold")
        self.assertIn("cache-to: type=gha", self.text)
        self.assertNotIn("docker/setup-qemu-action", self.text,
                         "QEMU is back: an architecture is being emulated instead of built natively")
        self.assertIn("runs-on: ubuntu-latest", self.text,
                      "amd64 builds on GitHub's own runner, not on the machine that serves the apps")
        self.assertIn("runs-on: ubuntu-24.04-arm", self.text,
                      "arm64 builds on a native arm64 runner, not under emulation")
        self.assertIn("platforms: linux/amd64", self.text)
        self.assertIn("platforms: linux/arm64", self.text)
        # The arm64 job used to wait on a repository variable because the home ARM64 runner had no
        # docker socket. It runs on GitHub's arm64 image now, so no gate: a gate that stays would
        # silently publish amd64-only manifests again.
        self.assertNotIn("ARM64_IMAGE_RUNNER", self.text,
                         "the arm64 gate is obsolete: hosted arm64 has a working docker socket")
        # The public tags are assembled from per-architecture ones; without that step `:full` would
        # name whichever architecture pushed last.
        self.assertIn("docker buildx imagetools create", self.text,
                      "no manifest merge: a multi-arch tag would be overwritten by the last push")

    def test_an_app_tag_is_not_compared_with_the_crate(self) -> None:
        """`duned-v0.11.16` and `v0.1.746` both trigger this workflow; only the first names a crate.

        The guard stripped `duned-v` off every ref, so an app tag was compared as itself: the job
        failed on `v0.1.746` with `tag duned-vv0.1.746 points at a tree whose crate is 0.11.15`, and
        every app tag would have gone red the same way.
        """
        self.assertLess(self.text.index('case "$REF" in'), self.text.index('tag="${REF#duned-v}"'),
                        "the prefix is stripped before the ref is known to be a duned tag")
        self.assertIn('duned-v*) ;;', self.text, "the guard no longer has a branch for duned tags alone")
        self.assertIn('not a duned tag', self.text, "nothing tells an app tag apart, so it fails")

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
        for tag in ["latest", "full"]:
            self.assertIn(f"${{image}}:{tag}", self.text, f"tag `{tag}` is no longer published")
        self.assertRegex(self.text, r"\$\{image\}:\$\{version\}", "the version tag is gone")
        self.assertNotIn("${image}:slim", self.text, "the retired image must not be published")
        self.assertEqual(self.text.count("file: deploy/docker/Dockerfile.full"), 2)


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

    def test_the_full_image_carries_the_four_harnesses_and_npm(self) -> None:
        image = os.environ.get("DUNEBOT_DOCKER_IMAGE_FULL")
        if not image:
            self.skipTest("set DUNEBOT_DOCKER_IMAGE_FULL to a built full image")
        # npm is here for one job: updating the two npm harnesses from Settings. It is the npm that
        # came with the image's Node tree, so it must answer — not merely sit in node_modules.
        npm = self._run("--entrypoint", "sh", image, "-c", "npm --version")
        self.assertEqual(npm.returncode, 0, npm.stderr)
        self.assertRegex(npm.stdout.strip(), r"^\d+\.", f"npm did not say its version: {npm.stdout!r}")
        # The four harnesses answer the same check the version board asks.
        for program, pattern in (("/usr/local/bin/opencode", r"\d"),
                                 ("/usr/local/bin/omp", r"omp/"),
                                 ("/usr/local/bin/codex", r"\d"),
                                 ("/usr/local/bin/dsh", r"\d")):
            answer = self._run("--entrypoint", program, image, "--version")
            self.assertEqual(answer.returncode, 0, f"{program}: {answer.stderr}")
            self.assertRegex(answer.stdout, pattern, program)
        # And nothing is built here: npm fetches harness packages, it is not a toolchain.
        tools = self._run("--entrypoint", "sh", image,
                          "-c", "command -v gcc cc make rustc cargo || exit 0")
        self.assertEqual(tools.stdout.strip(), "", f"a build tool is in the image: {tools.stdout!r}")


if __name__ == "__main__":
    unittest.main()
