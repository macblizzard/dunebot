"""The two integration keys: gated, masked, owner-only, and never echoed.

Composio and Tailscale are host-level keys the owner types into the Integrations panel. The screen
used to say "put a key at /etc/dune/composio.key or COMPOSIO_API_KEY, then press Refresh" — a shell
instruction in a settings pane. The routes exist now, and these guards hold the promises that make
them safe to ship:

* all six verbs are registered and behind the device gate;
* a read answers a mask and the source in force — there is no field that can carry the value;
* the file is written `0600` inside a `0700` folder from the moment it exists;
* the audit records the integration's *name*, never a key;
* Composio still resolves from the environment or the old path, and the answer says which won.

The route behaviour itself is proved against a running daemon in `duned/tests/integration_keys.rs`;
this file is the static half, and it is the half that fails when a later edit adds an echo.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
ROUTER = ROOT / "duned" / "src" / "main.rs"
KEYS_RS = ROOT / "duned" / "src" / "integration_keys.rs"
INTEGRATIONS_RS = ROOT / "duned" / "src" / "integrations.rs"
AUDIT_RS = ROOT / "duned" / "src" / "audit.rs"
WEB = ROOT / "duned" / "src" / "web" / "mod.rs"
SWIFT_STATE = ROOT / "Sources" / "DuneKit" / "Integrations.swift"
POINTER = ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
MAC_TAB = ROOT / "Apps" / "DuneMac" / "Views" / "IntegrationsTab.swift"
PHONE_TAB = ROOT / "Apps" / "DuneMobile" / "Views" / "IntegrationsScreen.swift"
DOC = ROOT / "docs" / "INTEGRATIONS.md"

ROUTER_SRC = ROUTER.read_text(encoding="utf-8")
KEYS_SRC = KEYS_RS.read_text(encoding="utf-8")
INTEGRATIONS_SRC = INTEGRATIONS_RS.read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    first = source.index(start)
    return source[first:source.index(end, first)]


class BothRoutesAreRegisteredAndGated(unittest.TestCase):
    def test_the_router_serves_all_six_verbs(self):
        for name in ("composio", "tailscale"):
            path = f'"/v1/integrations/{name}"'
            self.assertIn(path, ROUTER_SRC)
            at = ROUTER_SRC.index(path)
            window = ROUTER_SRC[at:at + 400]
            for verb in ("get(", "post(", "delete("):
                self.assertIn(verb, window,
                              f"{path} must answer GET, POST and DELETE (missing {verb})")

    def test_every_handler_is_behind_the_device_gate(self):
        # The three shared implementations are where the handlers delegate, so the gate belongs
        # there — and each of them must call `require_device` before it reads or writes anything.
        for signature in ("async fn key_status(", "async fn key_store(", "async fn key_remove("):
            body = block(INTEGRATIONS_SRC, signature, "\n}\n")
            self.assertIn("require_device(", body, f"{signature} must be gated")

    def test_the_web_app_has_the_same_two_cards(self):
        self.assertIn('.route("/app/integrations/{name}", post(set_integration_key))', WEB.read_text(encoding="utf-8"))
        self.assertIn('.route("/app/integrations/{name}/delete", post(delete_integration_key))',
                      WEB.read_text(encoding="utf-8"))
        web = WEB.read_text(encoding="utf-8")
        self.assertIn("fn integration_cards(", web)
        self.assertIn('input type="password" name="key"', web)


class AKeyIsNeverAnswered(unittest.TestCase):
    def test_the_status_shape_has_no_field_for_a_key(self):
        body = block(INTEGRATIONS_SRC, "fn key_json(", "\n}\n")
        for field in ('"name"', '"label"', '"purpose"', '"configured"', '"mask"', '"source"', '"path"'):
            self.assertIn(field, body)
        self.assertNotIn('"key"', body, "the status answer must not carry a key field")
        self.assertIn("status.mask", body)

    def test_the_mask_keeps_only_the_last_four_and_only_when_long_enough(self):
        body = block(KEYS_SRC, "pub fn mask(value: &str) -> String {", "\n}\n")
        self.assertIn("MASK_MIN_CHARS", body)
        self.assertIn('format!("••••{tail}")', body)
        self.assertIn('return "••••".to_string();', body)

    def test_the_swift_model_cannot_hold_a_value(self):
        source = SWIFT_STATE.read_text(encoding="utf-8")
        body = block(source, "public struct IntegrationKeyState: Codable", "\n}\n")
        self.assertIn("public let mask: String?", body)
        self.assertIn("public let source: String", body)
        self.assertNotRegex(body, r"public let key\b",
                            "the app's model has no property that could hold the key")
        self.assertNotIn("public let value", body)

    def test_the_store_is_owner_only_from_the_moment_it_exists(self):
        body = block(KEYS_SRC, "fn write_private(path: &Path, text: &str)", "\n}\n")
        self.assertIn(".mode(0o600)", body, "the mode is set on open, not by a chmod afterwards")
        self.assertIn("from_mode(0o700)", body, "the folder is owner-only too")
        self.assertIn("std::fs::rename(&temp, path)", body, "temp file, then rename")
        self.assertIn("file.sync_all()", body)

    def test_nothing_in_the_key_module_logs_a_value(self):
        self.assertNotIn("println!", KEYS_SRC)
        self.assertNotIn("eprintln!", KEYS_SRC)
        # The handler module writes lines about integrations; none of them interpolates the value.
        for line in INTEGRATIONS_SRC.splitlines():
            if "println!" not in line:
                continue
            for leak in ("{key}", "{parsed.key", "}.{key}", "key ="):
                self.assertNotIn(leak, line, f"a log line interpolates the key: {line.strip()}")


class TheAuditNamesTheIntegrationNotTheKey(unittest.TestCase):
    def test_the_events_exist_and_carry_names(self):
        audit = AUDIT_RS.read_text(encoding="utf-8")
        self.assertIn('"integrations.key_set"', audit)
        self.assertIn('"integrations.key_removed"', audit)

    def test_the_audit_call_passes_the_integration_id(self):
        body = block(INTEGRATIONS_SRC, "fn key_audit(", "\n}\n")
        self.assertIn("method: Some(name),", body)
        self.assertIn("reason: Some(reason),", body)
        self.assertNotIn("parsed.key", body, "only names and outcomes are recorded")


class TheOldSourcesStillWork(unittest.TestCase):
    def test_resolution_order_and_the_source_name(self):
        body = block(KEYS_SRC, "pub fn resolve(st: &AppState, id: &str)", "\n}\n")
        # Stored first, then the environment, then the host's .env, then the old path.
        self.assertLess(body.index("stored(st, id)"), body.index("non_empty_env(entry.env)"))
        self.assertLess(body.index("non_empty_env(entry.env)"), body.index("from_env_file("))
        self.assertLess(body.index("from_env_file("), body.index("entry.legacy_path"))
        for source in ('"stored"', '"environment"', '"env-file"', '"legacy-file"'):
            self.assertIn(source, body)

    def test_composio_is_resolved_per_call_not_frozen(self):
        self.assertIn("crate::integration_keys::resolve(st, crate::integration_keys::COMPOSIO)",
                      INTEGRATIONS_SRC)
        self.assertNotIn("static CLIENT: OnceLock<Composio>", INTEGRATIONS_SRC,
                         "a frozen key would ignore one typed into the panel")

    def test_the_docs_say_where_the_keys_live_and_how_to_rotate_them(self):
        doc = DOC.read_text(encoding="utf-8")
        self.assertIn("<state>/integrations/composio.key", doc)
        self.assertIn("<state>/integrations/tailscale.key", doc)
        self.assertIn("## The two integration keys", doc)
        self.assertIn("### Rotating a key", doc)
        self.assertIn("legacy-file", doc)


class BothShellsHaveTheCard(unittest.TestCase):
    def test_mac_and_phone_draw_a_secure_field_and_a_remove(self):
        for path in (MAC_TAB, PHONE_TAB):
            source = path.read_text(encoding="utf-8")
            self.assertIn("SecureField(", source, path.name)
            self.assertIn('"Remove"', source, path.name)
            self.assertIn("setIntegrationKey(", source, path.name)
            self.assertIn("removeIntegrationKey(", source, path.name)
            self.assertIn("IntegrationKeyState", source, path.name)
            # The old shell instruction is gone; the fix belongs on the screen.
            self.assertNotIn("/etc/dune/composio.key", source,
                             f"{path.name} must not send the owner to a shell")

    def test_the_client_methods_exist_at_every_layer(self):
        pointer = POINTER.read_text(encoding="utf-8")
        for name in ("func integrationKey(", "func setIntegrationKey(", "func deleteIntegrationKey("):
            self.assertIn(name, pointer)
        model = MODEL.read_text(encoding="utf-8")
        for name in ("func integrationKey(", "func setIntegrationKey(", "func removeIntegrationKey("):
            self.assertIn(name, model)


if __name__ == "__main__":
    unittest.main()

class EveryServiceOffersAConnection(unittest.TestCase):
    """A card with no control is a dead end, and that is what shipped once.

    The footer's branches are: connected (rename/remove), busy/waiting, a key-based service
    ("Connect with a key"), and an ordinary Composio service ("Connect"). The last one had lost its
    button and left a stray modifier chain, so Gmail and Calendar drew a status and a blurb and
    nothing to press.
    """

    def setUp(self) -> None:
        self.source = pathlib.Path("Apps/DuneMac/Views/IntegrationsTab.swift").read_text()

    def test_the_ordinary_connect_button_exists(self) -> None:
        self.assertIn('Button("Connect")', self.source)

    def test_the_key_based_button_exists(self) -> None:
        self.assertIn('Button("Connect with a key")', self.source)

    def test_the_oauth_branch_is_reachable_and_not_a_stray_chain(self) -> None:
        # The two branches must be siblings: `else if service.keyBased` followed by a plain `else`.
        key = self.source.index("} else if service.keyBased {")
        tail = self.source[key:]
        end = tail.index("\n        }\n")
        branch = tail[:end]
        self.assertIn('Button("Connect with a key")', branch)
        self.assertIn("} else {", branch, "the ordinary Connect branch is back")
        self.assertNotIn(".controlSize(.mini)\n                .controlSize(.small)", branch)

    def test_every_card_explains_a_disabled_button(self) -> None:
        # A button the owner cannot press has to say why, in words, on the card.
        self.assertIn("Add a Composio key above first", self.source)
        self.assertIn("does not offer", self.source)

