"""Remove must forget: a device the host no longer holds cannot be drawn, and a refusal must show.

The owner's report, from the phone's Settings → Devices: eleven rows, most of them marked revoked
with a red **Remove**, and pressing it left the row exactly where it was.

Measured on the host (`full-0.31`):

* `GET /v1/devices` returned **four** records while the screen drew eleven, so the screen was
  showing rows the host did not have;
* `DELETE /v1/devices/{id}` answered **200 for a bogus id**, with `revoked: false` — it revokes a
  session and never removes a device, and it told the caller it had done something whatever it was
  handed;
* a signed-in phone's list is the **sessions** list (`docs/ACCOUNTS.md` §2), and there was no route
  that forgot a revoked session at all, so its Remove button could only ever refuse locally.

Swift and Rust do not both build on this host, so the app half is a source guard: it pins that the
pane *assigns* the host's answer rather than merging into its own rows, and that a refused removal
keeps the row and prints the host's sentence beside it. `duned/src/routes.rs` holds the Rust tests
that exercise the routes themselves.
"""

from __future__ import annotations

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
APPS = ROOT / "Apps"
ENV = (APPS / "DuneMobile" / "App" / "AppEnvironment.swift").read_text(encoding="utf-8")
SETTINGS = (APPS / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(encoding="utf-8")
BRIDGE = (APPS / "DuneMobile" / "Networking" / "BridgeService.swift").read_text(encoding="utf-8")
MAC_VIEW = (APPS / "DuneMac" / "Views" / "MacDevicesView.swift").read_text(encoding="utf-8")
MAC_SERVICE = (APPS / "DuneMac" / "Pairing" / "MacDeviceService.swift").read_text(encoding="utf-8")
ACCOUNT = (ROOT / "Sources" / "DuneKit" / "AccountSession.swift").read_text(encoding="utf-8")
ROUTES = (ROOT / "duned" / "src" / "routes.rs").read_text(encoding="utf-8")
ACCOUNTS = (ROOT / "duned" / "src" / "accounts.rs").read_text(encoding="utf-8")
STORE = (ROOT / "duned" / "src" / "store.rs").read_text(encoding="utf-8")
MAIN = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (`test_harness_only_apps.py`)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class TheListIsTheHostsList(unittest.TestCase):
    """A pane that merges invents rows; the host's answer is the whole list, every time."""

    def setUp(self) -> None:
        self.load = block(ENV, "func loadDevices() async {", "func revoke(")

    def test_the_phone_assigns_what_the_host_answered(self) -> None:
        self.assertIn("fetched = try await bridge.devices(", self.load)
        self.assertIn("fetched = try await AccountSignInClient(", self.load)
        self.assertIn("devices = fetched", self.load)
        self.assertLess(self.load.index("guard store.host == host"), self.load.index("devices = fetched"))

    def test_it_never_appends_or_inserts_into_the_rows_it_had(self) -> None:
        # This is the shape the defect had: eleven rows on the screen, four on the host, and every
        # Remove pressing a row the host had already forgotten.
        for merge in ("devices +=", "devices.append(", "devices.insert(", "devices.append(contentsOf:"):
            self.assertNotIn(merge, self.load, f"`{merge}` merges the host's list into a local one")
        self.assertIn("Assign, never merge", self.load)

    def test_the_mac_pane_assigns_too(self) -> None:
        self.assertIn("devices = result", MAC_VIEW)
        self.assertIn("Replaced, never merged", MAC_VIEW)


class ARemovalThatIsRefusedSaysSoBesideTheRow(unittest.TestCase):
    """A refusal is about one row, and the row must survive it."""

    def setUp(self) -> None:
        self.remove = block(ENV, "func removeRevoked(_ device: PairedDevice) async {", "// MARK: - Errors")

    def test_the_refusal_is_kept_against_that_device(self) -> None:
        self.assertIn("removeErrors[device.deviceID] = message(for: error)", self.remove)
        # Not a list-wide banner: the sentence belongs where the press happened.
        self.assertIn("@Published private(set) var removeErrors: [String: String]", ENV)
        self.assertIn("if let refusal = app.removeErrors[device.deviceID]", SETTINGS)
        self.assertIn("Text(refusal)", SETTINGS)

    def test_the_failure_path_does_not_edit_the_list(self) -> None:
        catch = self.remove.split("} catch {", 1)[1]
        self.assertNotIn("devices.remove", catch)
        self.assertNotIn("devices = []", catch)
        self.assertNotIn("devices = devices.filter", catch)

    def test_a_success_rereads_instead_of_editing(self) -> None:
        self.assertIn("await loadDevices()", self.remove)

    def test_a_signed_in_phone_asks_the_host_instead_of_refusing_locally(self) -> None:
        # The old local refusal ("A revoked sign-in stays in the host's list") was true only while
        # the host had no route for it; it left the row on screen for ever.
        self.assertNotIn("there is nothing to remove", self.remove)
        self.assertIn(".purge(sessionID: device.deviceID, account: account)", self.remove)
        self.assertIn("public func purge(sessionID:", ACCOUNT)
        self.assertIn('"v1/account/sessions"', ACCOUNT)
        self.assertIn('appendingPathComponent("revoked")', ACCOUNT)

    def test_the_mac_asks_the_right_second_step_for_each_kind_of_row(self) -> None:
        self.assertIn('["v1", "account", "sessions", id, "revoked"]', MAC_SERVICE)
        self.assertIn('["v1", "devices", id, "revoked"]', MAC_SERVICE)
        self.assertIn("if address.isAccount", MAC_SERVICE)
        # And its refusal lands beside the row that was pressed, too.
        self.assertIn("rowErrors[device.deviceID] = error.localizedDescription", MAC_VIEW)
        self.assertIn("rowErrors[device.deviceID]", MAC_VIEW)


class TheHostHasARealSecondStep(unittest.TestCase):
    """The routes behind those buttons, pinned where they are written."""

    def setUp(self) -> None:
        self.revoke = block(ROUTES, "pub async fn revoke(", "pub async fn delete_revoked_device(")
        self.purge = block(ROUTES, "pub(crate) fn purge_id(", "pub(crate) fn require_device(")

    def test_the_old_delete_never_claims_success_for_an_unknown_id(self) -> None:
        self.assertIn("if !st.store.knows(&device_id)", self.revoke)
        self.assertIn("StatusCode::NOT_FOUND", self.revoke)
        self.assertIn("this host has no device with the id", self.revoke)

    def test_the_old_delete_reports_the_state_it_left(self) -> None:
        self.assertIn('"revoked": true', self.revoke)
        self.assertIn('"device_record_revoked": st.store.device_revoked(&device_id)', self.revoke)
        self.assertNotIn('"revoked": revoked', self.revoke)

    def test_the_purge_answers_removed_and_the_id(self) -> None:
        self.assertIn('Ok(Json(json!({ "removed": true, "id": id })))', self.purge)

    def test_a_live_device_is_refused_with_a_sentence(self) -> None:
        self.assertIn('"live"', self.purge)
        self.assertIn("Revoke it first, then remove it.", self.purge)
        self.assertIn("StatusCode::CONFLICT", self.purge)

    def test_an_unknown_id_is_a_404_that_names_it(self) -> None:
        # `purge` answers "missing" for an id no table holds; the route's last arm is that answer.
        self.assertIn('_ => Err((', self.purge)
        self.assertIn("this host has no {noun} with the id {id}", self.purge)
        store_purge = block(STORE, "pub fn purge(&self, id: &str)", "pub fn add_attachment(")
        self.assertIn('"missing"', store_purge)

    def test_forgetting_removes_the_rows_keyed_to_the_id(self) -> None:
        for table in ("devices", "sessions", "attachments", "push_targets"):
            self.assertIn(f"DELETE FROM {table}", STORE)
        purge = block(STORE, "pub fn purge(&self, id: &str)", "pub fn add_attachment(")
        for table in ("devices", "sessions", "attachments", "push_targets"):
            self.assertIn(f"DELETE FROM {table}", purge)
        # One transaction: a half-purged device is a bearer with no record behind it.
        self.assertIn("conn.transaction()", purge)
        self.assertIn("tx.commit()", purge)

    def test_a_forgotten_device_loses_the_bearer_it_was_holding(self) -> None:
        self.assertIn("st.tickets.forget(id)", self.purge)

    def test_the_second_step_is_documented_in_the_module_doc(self) -> None:
        self.assertIn("Removing a device takes two verbs", ROUTES)
        self.assertIn("**forgets** an already-revoked device", ROUTES)

    def test_a_signed_in_phone_has_its_own_second_step(self) -> None:
        self.assertIn("pub async fn purge_session(", ACCOUNTS)
        self.assertIn("crate::routes::purge_id(&st, &session_id, \"session\")", ACCOUNTS)
        self.assertIn('"/v1/account/sessions/{session_id}/revoked"', MAIN)
        self.assertIn("delete(accounts::purge_session)", MAIN)


if __name__ == "__main__":
    unittest.main()
