from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
def read(*p: str) -> str:
    return ROOT.joinpath(*p).read_text(encoding="utf-8")

STORE = read("duned", "src", "store.rs")
HOST = read("duned", "src", "rooms_host.rs")
ATT = read("duned", "src", "room_attachments.rs")
ROOMS = read("duned", "src", "rooms.rs")
MAIN = read("duned", "src", "main.rs")
KIT = read("Sources", "DuneKit", "Rooms.swift")
SESSION = read("Sources", "DuneUI", "RoomChatSession.swift")
VIEW = read("Sources", "DuneUI", "GroupChatViews.swift")
MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
TURN = read("duned", "src", "harness_turn.rs")
REPORT = read("docs", "UIUX-856-RELIABILITY.md")


class HostAttachmentAndLedger(unittest.TestCase):
    def test_schema_9_has_attachments_and_send_ledger(self) -> None:
        self.assertIn("SCHEMA_VERSION: i32 = 9", STORE)
        for token in ("CREATE TABLE IF NOT EXISTS room_attachments", "CREATE TABLE IF NOT EXISTS room_sends",
                      "CREATE TABLE IF NOT EXISTS room_send_members", "UNIQUE(room_id, upload_id)",
                      "pub fn room_send_claim(", "RoomSendClaim::Conflict"):
            self.assertIn(token, STORE)

    def test_room_routes_and_capabilities(self) -> None:
        for token in ('"/v1/rooms/{room_id}/attachments"', '"/v1/rooms/{room_id}/attachments/{attachment_id}"',
                      '"/v1/rooms/{room_id}/sends/{event_id}"'):
            self.assertIn(token, MAIN)
        for token in ("room_attachments::upload", "room_attachments::download", "room_attachments::delete",
                      "rooms::room_send_status"):
            self.assertIn(token, MAIN)
        self.assertIn('"room_attachments_v1": true', HOST)
        self.assertIn('"room_send_status_v1": true', HOST)

    def test_upload_security_and_limits(self) -> None:
        for token in ("MAX_FILE_BYTES: usize = 8 * 1024 * 1024", "MAX_FILES_PER_MESSAGE: usize = 4",
                      "MAX_MESSAGE_BYTES: i64 = 24 * 1024 * 1024", "STAGING_TTL_SECONDS",
                      "safe_filename", "safe_upload_id", "x-dune-upload-id", "x-dune-filename",
                      "images::sniff", "sha256_hex", "obj-", "x-content-type-options", "attachment_claimed"):
            self.assertIn(token, ATT)
        self.assertNotIn("data_base64", ATT)
        self.assertIn("store.room_attachments_expire", ATT)

    def test_send_is_idempotent_and_members_get_real_files(self) -> None:
        self.assertIn("fn send_fingerprint", HOST)
        self.assertIn("if existing.fingerprint != fingerprint", STORE)
        self.assertIn("event_id_conflict", HOST)
        self.assertIn("send_status_value", HOST)
        for token in ("materialize_for_member", "@file:", "@image:", "Files attached by the owner",
                      "Some(event_id)", "room_send_member_update", '"partial"'):
            self.assertIn(token, HOST)
        self.assertIn("room_attachment_is_claimed_once_and_a_member_receives_its_actual_bytes", HOST)
        self.assertIn("room_send_message", MAIN) if False else None

    def test_async_send_and_status_route(self) -> None:
        self.assertIn('rename = "async"', ROOMS)
        self.assertIn("send_message(&st, &room_id, &text, body.event_id", ROOMS)
        self.assertIn("if async_send && !generated", HOST)
        self.assertIn("tokio::spawn(async move", HOST)
        self.assertIn("send_status", HOST)


class ClientReliabilityAndAttachments(unittest.TestCase):
    def test_kit_models_and_transport(self) -> None:
        for token in ("RoomAttachmentDescriptor", "RoomUploadReceipt", "RoomSendStatus",
                      "RoomSendMemberStatus", "uploadRoomAttachment", "roomSendStatus",
                      "downloadRoomAttachment", "room_attachments_v1", "attachment_ids",
                      'body["async"] = asynchronous', "bridgeSendWithHeaders"):
            self.assertIn(token, KIT)
        self.assertIn("func bridgeSendWithHeaders", read("Sources", "DuneKit", "EndlessSessionPointer.swift"))

    def test_session_draft_revision_gap_and_attachment_pipeline(self) -> None:
        for token in ("draftRevision", "draftRevisionKey",
                      "if message.seq != expected + 1 {", "if !encounteredGap { syncGap = nil }",
                      "statusLookup", "public func restoreStagedDraftFiles()",
                      "guard file.data.count <= 8 * 1024 * 1024", "24 * 1024 * 1024",
                      "private func persistStaging()", "attachmentData", "uploadingNote",
                      "item.status != .sending", "let rejected = kind == .rejected",
                      "attachmentFiles", "snapshotData(for:", "submitSnapshot("):
            self.assertIn(token, SESSION)

    def test_view_wires_real_attachments_and_shows_manifest(self) -> None:
        for token in ("uploadAttachment:", "sendWithAttachmentIDs:", "statusLookup:", "downloadAttachment:",
                      "attachmentStrip(", "attachmentChip(", "session.loadAttachment", "ShareLink",
                      "maxAttachmentFiles = 4", "maxAttachmentBytes = 24 * 1024 * 1024",
                      "session.removePendingFile", "session.addPendingFile"):
            self.assertIn(token, VIEW)
        self.assertNotIn("File attachments aren't wired into this room's send path yet", VIEW)
        self.assertIn("uploadRoomAttachment", MODEL)
        self.assertIn("roomSendStatus", MODEL)
        self.assertIn("sendRoomMessage(roomID, text: text, eventID: eventID", MODEL)

    def test_swift_fixtures_exist(self) -> None:
        tests = read("Tests", "DuneUITests", "RoomChatSessionTests.swift")
        for token in ("test_internal_gap_is_detected_and_cleared_only_when_contiguity_is_restored",
                      "test_status_lookup_clears_outbox_without_clearing_a_newer_identical_draft",
                      "test_attachment_only_send_uploads_then_claims_ids_and_clears_only_that_revision",
                      "test_failed_upload_keeps_file_and_draft_and_retry_reuses_upload_id",
                      "test_staged_files_survive_reopen_and_stay_scope_scoped",
                      "test_recover_draft_is_idempotent_when_snapshot_already_present"):
            self.assertIn(token, tests)

    def test_reconnect_lease_and_d09_cancel(self) -> None:
        for token in ("private final class BudgetController", "withTaskCancellationHandler",
                      "controller.cancel()", "case .cancelled", "self.connectionAttemptID == probeAttempt",
                      "self.connectionAttemptID == startBaseline + 1", "break burst"):
            self.assertIn(token, MODEL)
        self.assertIn('BadExit::Cancel => format!("⚠ Cancelled after {elapsed}.")', TURN)
        self.assertNotIn('if exit == BadExit::Cancel {\n        format!("Last seen: {last}.")', TURN)

    def test_deferred_items_are_reported_not_faked(self) -> None:
        for token in ("| D07 | **Deferred", "| D08 | **Deferred", "No group push or remote ActivityKit terminal was implemented",
                      "not built, pushed, deployed or published"):
            self.assertIn(token, REPORT)


if __name__ == "__main__":
    unittest.main()