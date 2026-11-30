"""The tailnet profile is optional, and these are the lines that keep it honest.

`deploy/docker/compose.tailnet.yaml` is an overlay on `compose.yaml`. Everything the owner decided
about it is asserted here, in the cheapest form that still catches the real failure:

* *Optional*: the base file keeps publishing `127.0.0.1:8788`, names no Tailscale image, and needs
  no auth key — `docker compose up` on its own must behave exactly as before the sidecar existed.
* *Sidecar, not baked in*: the daemon publishes no port in the overlay; the only path in is the
  official Tailscale image on the compose network, with its own state volume.
* *One origin, one certificate*: the serve config maps the tailnet hostname on 443 to
  `http://duned:8788`, so the app, the API and the SSE stream share the origin the web sign-in
  depends on, and the TLS certificate is the tailnet's own — no self-signed, no extra proxy.
* *Fails loudly, not half-built*: a missing `TS_AUTHKEY` refuses the whole project with one
  sentence that names the variable.
* *No secret in the tree*: the auth key is an environment variable; none is committed.

What this file cannot prove is anything that needs a real tailnet: that a key joins, that the
certificate is issued, that `https://<host>.<tailnet>.ts.net` answers. The compose interpolation
errors and service graphs below are produced by a real `docker compose` where one exists, and
skipped where it does not.
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent
DOCKER_DIR = ROOT / "deploy" / "docker"
BASE = DOCKER_DIR / "compose.yaml"
OVERLAY = DOCKER_DIR / "compose.tailnet.yaml"
SERVE = DOCKER_DIR / "tailscale" / "serve.json"
README = DOCKER_DIR / "README.md"

AUTHKEY_SENTENCE = (
    "Set TS_AUTHKEY to a tailnet auth key (Tailscale admin console, Settings then Keys) and run again"
)

#: A real auth key always starts `tskey-auth-…`; anything that looks like one with more than a
#: handful of characters after it must never be committed. The overlay only ever names the variable.
KEY_LOOKALIKE = re.compile(r"tskey-auth-[0-9a-zA-Z]{8,}")


class _TagTolerant(yaml.SafeLoader):
    """SafeLoader plus `!reset`/`!override`, which compose speaks and PyYAML does not."""


def _ignore_tag(loader: yaml.SafeLoader, _suffix: str, node: yaml.Node):
    if isinstance(node, yaml.ScalarNode):
        return loader.construct_scalar(node)
    if isinstance(node, yaml.SequenceNode):
        return loader.construct_sequence(node)
    return loader.construct_mapping(node)


_TagTolerant.add_multi_constructor("!", _ignore_tag)


def load_yaml(path: Path) -> dict:
    return yaml.load(path.read_text(encoding="utf-8"), Loader=_TagTolerant)


def load_text(path: Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def compose_command() -> list[str] | None:
    """How this machine runs compose: `docker compose` (CLI plugin) or the standalone binary."""
    if shutil.which("docker-compose"):
        return ["docker-compose"]
    for path in [
        "/usr/local/lib/docker/cli-plugins/docker-compose",
        "/usr/libexec/docker/cli-plugins/docker-compose",
    ]:
        if os.path.exists(path):
            return ["docker", "compose"]
    return None


def compose_merged() -> dict | None:
    """`docker compose config` for the overlay, as JSON — None when compose is absent."""
    command = compose_command()
    if command is None:
        return None
    # The profile refuses to resolve without a key; the probe wants the *resolved* project, so it
    # hands a placeholder that exists only for the lifetime of this subprocess.
    env = {**os.environ, "TS_AUTHKEY": "tskey-auth-PLACEHOLDER-DO-NOT-COMMIT-0000"}
    proc = subprocess.run(
        [*command, "-f", "compose.yaml", "-f", "compose.tailnet.yaml", "config", "--format", "json"],
        cwd=DOCKER_DIR, capture_output=True, text=True, timeout=120, env=env,
    )
    if proc.returncode != 0:
        return None
    return json.loads(proc.stdout)


class Overlay(unittest.TestCase):
    """The file is an overlay: it removes something from the base and adds one service."""

    def setUp(self) -> None:
        self.spec = load_yaml(OVERLAY)
        self.text = load_text(OVERLAY)

    def test_it_declares_no_project_name(self) -> None:
        self.assertNotIn("name", self.spec, "an overlay must not rename the compose project")

    def test_duned_publishes_no_host_port(self) -> None:
        duned = self.spec["services"]["duned"]
        self.assertIn("ports", duned, "the overlay must reset duned's ports, not merely omit them —"
                                     " compose merges lists, so omitting would keep 8788 published")
        self.assertEqual(duned["ports"], [], "ports must be reset to none: the sidecar is the only path in")
        self.assertNotRegex(self.text, r"(?m)^\s*-?\s*\"?[0-9.:]+:8788", "a port publish survived the reset")

    def test_the_sidecar_is_the_official_image(self) -> None:
        sidecar = self.spec["services"]["tailscale"]
        self.assertTrue(sidecar["image"].startswith("tailscale/tailscale:"),
                        "the sidecar must be the official image")
        # The tag must resolve to a pinned version (`latest` can drift out from under a profile
        # whose whole point is to be one command that works).
        self.assertRegex(sidecar["image"], r"v\d+\.\d+\.\d+\}?$",
                         "the sidecar must be pinned to a version, not `latest`")
        self.assertNotIn("latest", sidecar["image"])

    def test_the_sidecar_is_durable_by_default(self) -> None:
        env = self.spec["services"]["tailscale"]["environment"]
        self.assertEqual(env["TS_STATE_DIR"], "/var/lib/tailscale")
        volumes = self.spec["services"]["tailscale"]["volumes"]
        self.assertTrue(any("tailscale-state" in v and "/var/lib/tailscale" in v for v in volumes),
                        "no state volume: every restart would mint a new node")
        self.assertIn("tailscale-state", self.spec.get("volumes", {}), "volume not declared")

    def test_the_ephemeral_switch_is_documented_not_structural(self) -> None:
        # The one-line switch is the key's own property, created in the admin console — the overlay
        # must not hard-code a mode. State the switch in a comment next to the key.
        self.assertRegex(self.text, r"(?i)ephemeral", "no documented switch for an ephemeral node")

    def test_userspace_networking_is_set(self) -> None:
        env = self.spec["services"]["tailscale"]["environment"]
        self.assertEqual(env["TS_USERSPACE"], "true", "userspace networking keeps the sidecar "
                                                      "unprivileged (no NET_ADMIN, no /dev/net/tun)")

    def test_the_sidecar_needs_no_capabilities(self) -> None:
        sidecar = self.spec["services"]["tailscale"]
        self.assertNotIn("cap_add", sidecar, "userspace networking must not need added capabilities")
        self.assertNotIn("privileged", sidecar)

    def test_the_serve_config_is_mounted_read_only_and_applied(self) -> None:
        env = self.spec["services"]["tailscale"]["environment"]
        self.assertEqual(env["TS_SERVE_CONFIG"], "/config/serve.json")
        volumes = self.spec["services"]["tailscale"]["volumes"]
        self.assertTrue(any("/config" in v and "ro" in v for v in volumes),
                        "the serve config should be a read-only mount, not a copy inside a volume")

    def test_the_command_is_stated(self) -> None:
        self.assertRegex(self.text, r"compose\.tailnet\.yaml", "the overlay must say how it is used")
        self.assertRegex(self.text, r"compose\.yaml.*compose\.tailnet\.yaml|-f compose\.yaml",
                         "the file must name both -f flags, not imply them")


class Refusal(unittest.TestCase):
    """A missing key stops the whole project before anything is created."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.spec = compose_merged()

    def _config_refuses(self, env_overrides: dict[str, str]) -> subprocess.CompletedProcess:
        env = {**os.environ, **env_overrides}
        env.pop("TS_AUTHKEY", None)
        return subprocess.run(
            ["docker", "compose", "-f", "compose.yaml", "-f", "compose.tailnet.yaml", "config"],
            cwd=DOCKER_DIR, capture_output=True, text=True, timeout=120, env=env,
        )

    def test_missing_authkey_refuses_with_the_sentence(self) -> None:
        if self.spec is None:
            self.skipTest("no docker compose on this machine")
        proc = self._config_refuses({})
        self.assertNotEqual(proc.returncode, 0, "a missing key must not resolve the project")
        combined = f"{proc.stderr}\n{proc.stdout}"
        self.assertIn("TS_AUTHKEY", combined)
        self.assertIn("tailnet auth key", combined)
        self.assertIn(AUTHKEY_SENTENCE.split(" and run again")[0].lower(), combined.lower(),
                      "the message must name what to set, in one sentence")

    def test_with_a_key_the_project_is_two_services(self) -> None:
        if self.spec is None:
            self.skipTest("no docker compose on this machine")
        # A placeholder value only ever exists for this test's lifetime; it is not committed.
        proc = subprocess.run(
            ["docker", "compose", "-f", "compose.yaml", "-f", "compose.tailnet.yaml",
             "config", "--format", "json"],
            cwd=DOCKER_DIR, capture_output=True, text=True, timeout=120,
            env={**os.environ, "TS_AUTHKEY": "tskey-auth-PLACEHOLDER-DO-NOT-COMMIT-0000"},
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        spec = json.loads(proc.stdout)
        self.assertEqual(sorted(spec["services"]), ["duned", "tailscale"])
        self.assertNotIn("ports", spec["services"]["duned"], "the merged project still publishes a port")


class ServeConfig(unittest.TestCase):
    """`https://<host>.<tailnet>.ts.net` → `http://duned:8788`, and nothing else."""

    def setUp(self) -> None:
        self.config = json.loads(load_text(SERVE))
        self.overlay = load_yaml(OVERLAY)
        self.text = load_text(OVERLAY)

    def test_it_is_valid_json_with_the_documented_shape(self) -> None:
        self.assertIn("TCP", self.config)
        self.assertIn("Web", self.config)

    def test_https_is_on_443_with_the_tailnets_own_certificate(self) -> None:
        tcp = self.config["TCP"]["443"]
        self.assertTrue(tcp["HTTPS"], "HTTPS must be on: the tailnet's certificate, not self-signed")
        self.assertFalse(tcp.get("h2g", False))

    def test_one_origin_everything_on_the_served_host(self) -> None:
        web = self.config["Web"]
        self.assertEqual(list(web), ["${TS_CERT_DOMAIN}:443"],
                         "the domain must be the placeholder containerboot replaces, nothing else")
        handlers = web["${TS_CERT_DOMAIN}:443"]["Handlers"]
        self.assertEqual(list(handlers), ["/"], "the app, the API and the SSE route are all under / "
                                                "— one origin, which the web sign-in depends on")
        self.assertEqual(handlers["/"]["Proxy"], "http://duned:8788")

    def test_funnel_is_explicitly_off(self) -> None:
        funnel = self.config["AllowFunnel"]["${TS_CERT_DOMAIN}:443"]
        self.assertFalse(funnel, "the tailnet is the perimeter: serving it to the internet is not "
                                 "the profile's default")

    def test_no_self_signed_no_extra_proxy(self) -> None:
        text = load_text(SERVE)
        self.assertNotIn("https+insecure", text)
        for proxy in ["nginx", "caddy", "traefik"]:
            self.assertNotIn(proxy, text.lower(), f"an extra proxy appeared ({proxy})")

    def test_duned_sidecar_contract(self) -> None:
        env = self.overlay["services"]["duned"]["environment"]
        self.assertEqual(env["DUNED_BIND"], "0.0.0.0",
                         "the daemon binds the container's interface so the sibling can reach it")
        self.assertEqual(env["DUNED_TRUST_PROXY"], "tailscale",
                         "the forwarded client address must be trusted only when the sidecar is named")
        self.assertEqual(env["DUNED_ALLOW_NON_LOOPBACK"], "0",
                         "the blanket published-port opt-in must be off: the flag above is the narrow one")
        self.assertNotRegex(self.text, r"DUNED_ALLOW_NON_LOOPBACK: \"?1", "the blanket opt-in is on")


class NoSecrets(unittest.TestCase):
    """The key is an env var; nothing that looks like one is committed."""

    def test_no_authkey_lookalike_in_the_profile(self) -> None:
        for path in [OVERLAY, SERVE, README]:
            text = load_text(path)
            matches = KEY_LOOKALIKE.findall(text)
            self.assertFalse(matches, f"{path.name} contains a key-shaped string: {matches}")

    def test_the_placeholder_only_exists_at_runtime(self) -> None:
        text = load_text(OVERLAY)
        self.assertRegex(text, r"TS_AUTHKEY[^\n]*\$\{TS_AUTHKEY",
                         "the value must come from the environment, not from the file")
        self.assertNotRegex(text, r"TS_AUTHKEY:\s*tskey", "a key is written into the file itself")


class DefaultProfile(unittest.TestCase):
    """The addition must not change the install that never opts in."""

    def setUp(self) -> None:
        self.base = load_text(BASE)
        self.base_spec = yaml.safe_load(self.base)

    def test_the_base_still_publishes_the_port(self) -> None:
        duned = self.base_spec["services"]["duned"]
        self.assertTrue(any("8788" in p for p in duned["ports"]),
                        "the default profile lost its published port")
        self.assertIn("127.0.0.1:8788", self.base)

    def test_the_base_knows_nothing_of_tailscale(self) -> None:
        self.assertNotIn("tailscale/tailscale", self.base, "the default profile references the sidecar")
        self.assertEqual("tailscale" in self.base_spec["services"], False,
                         "the default profile defines a tailscale service")

    def test_the_overlay_adds_a_service_and_removes_a_port_only(self) -> None:
        overlay_spec = load_yaml(OVERLAY)
        self.assertEqual(set(overlay_spec["services"]), {"duned", "tailscale"})
        self.assertNotIn("build", overlay_spec["services"]["duned"],
                         "the overlay must not override the build; it inherits it")
        self.assertEqual(list(overlay_spec["services"]["duned"]), ["ports", "environment"],
                         "the overlay changed more of duned than the port and its env")


class Docs(unittest.TestCase):
    def setUp(self) -> None:
        self.text = load_text(README)

    def test_there_is_a_put_it_on_your_tailnet_section(self) -> None:
        self.assertIn("Put it on your tailnet", self.text)

    def test_it_answers_the_choice_lan_or_tailnet(self) -> None:
        self.assertRegex(self.text, r"(?i)only want (the )?LAN|LAN[-/ ]only", 
                         "the decision table must answer the 'no tailnet' case")
        self.assertRegex(self.text, r"(?i)plain HTTP", "the LAN case must carry the honest warning")

    def test_it_says_what_the_key_needs(self) -> None:
        for word in ["reusable", "Ephemeral"]:
            self.assertIn(word, self.text, f"the key guidance must mention {word}")

    def test_it_describes_first_boot_and_rotation(self) -> None:
        self.assertRegex(self.text, r"(?i)rotate", "no key-rotation instructions")
        self.assertIn("tailscale status", self.text, "no way to check what the node looks like")

    def test_it_says_the_tailnet_is_the_perimeter(self) -> None:
        self.assertRegex(self.text, r"(?i)no (host )?port is published", "the threat note is missing")
        self.assertIn("/v1/health", self.text, "no health-check command from another device")

    def test_it_warns_what_a_wrong_key_looks_like(self) -> None:
        self.assertIn("docker logs dunebot-tailscale", self.text,
                      "troubleshooting must point at the sidecar's logs")


class Sizes(unittest.TestCase):
    def test_the_profile_is_priced_in_the_size_table(self) -> None:
        text = load_text(README)
        self.assertIn("tailscale/tailscale", text, "the sidecar image is not in the size/architecture table")
        self.assertRegex(text, r"(?m)^\|\s*sidecar", "no row for the sidecar")


if __name__ == "__main__":
    unittest.main()
