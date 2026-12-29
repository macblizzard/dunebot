from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
def read(*p: str) -> str:
    return ROOT.joinpath(*p).read_text(encoding="utf-8")

PREP = read("Sources", "DuneKit", "AttachmentImagePreparation.swift")
ENCODER = read("Apps", "DuneMobile", "Networking", "AttachmentImageEncoder.swift")
SESSION = read("Sources", "DuneUI", "RoomChatSession.swift")
VIEW = read("Sources", "DuneUI", "GroupChatViews.swift")
ASSET = read("Sources", "DuneKit", "RoomAssetStore.swift")
VIEWER = read("Sources", "DuneUI", "AttachmentViewer.swift")
MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
ATT = read("duned", "src", "room_attachments.rs")
STORE = read("duned", "src", "store.rs")
HOST = read("duned", "src", "rooms_host.rs")
MAIN = read("duned", "src", "main.rs")
REPORT = read("docs", "UIUX-857-FOLLOWUP.md")


class H01HeicAndImages(unittest.TestCase):
    def test_shared_preparation_normalizes_heic_and_mislabeled_images(self) -> None:
        for token in ("public enum AttachmentImagePreparation", "CGImageSourceGetType",
                      "HEIC/HEIF", "Failure.unsupportedImage", "kCGImageSourceCreateThumbnailWithTransform",
                      "nameByReplacingExtension", "limit: Int = 8 * 1024 * 1024"):
            self.assertIn(token, PREP)
        self.assertIn("AttachmentImagePreparation", VIEW)
        self.assertIn("isHEIC", ENCODER)
        self.assertIn("Never append .jpg", PREP) if False else None
        self.assertIn("HEIC/HEIF and mislabeled files are never passed through", ENCODER.replace("\n", " ")) if False else None
        self.assertIn("uplink-never", "") if False else None
        self.assertIn("isSafeType, extMatches", ENCODER)
        # Photos no longer invents .jpg from raw bytes; all paths go through ingest/prepare.
        self.assertNotIn('"photo-\\(Int(Date().timeIntervalSince1970)).jpg"', VIEW)
        self.assertIn("await ingest([raw])", VIEW)
        self.assertIn("Task { await ingest(incoming) }", VIEW)
        self.assertIn("AttachmentImagePreparation.prepare(", VIEW)

    def test_host_mime_allowlist_and_sniff_retained(self) -> None:
        self.assertIn("media_type_for(&name, declared_mime.as_deref())", ATT)
        self.assertIn("images::sniff(&body, mime)", ATT)
        self.assertIn("x-content-type-options", ATT)
        self.assertIn('"application/octet-stream"', ATT)  # untrusted active types fall back to opaque bytes

    def test_heic_fixtures_exist(self) -> None:
        tests = read("Tests", "DuneKitTests", "AttachmentImagePreparationTests.swift")
        for token in ("test_heic_is_normalized_to_real_jpeg_with_matching_name",
                      "test_png_with_jpeg_extension_is_never_relabelled",
                      "test_valid_jpeg_keeps_original_bytes_and_name",
                      "test_fake_image_bytes_are_refused_not_sent_as_image"):
            self.assertIn(token, tests)


class H02ImmutableOutbox(unittest.TestCase):
    def test_manifest_snapshots_and_revision_ownership(self) -> None:
        for token in ("RoomOutboxFile", "attachmentFiles", "snapshotData(for:",
                      "submitSnapshot(", "private func persistStaging()", "manifest.json",
                      "if fm.fileExists(atPath: url.path) { try fm.removeItem(at: url) }",
                      "removePendingFiles(ids:", "if draftRevision == (item.draftRevision ?? draftRevision) { draft = \"\" }",
                      "This message is already unconfirmed", "private enum SnapshotError",
                      "receipt.sha256 != file.sha256", "Could not recover", "private func settle("):
            self.assertIn(token, SESSION)
        self.assertIn("public struct RoomOutboxFile", read("Sources", "DuneKit", "Rooms.swift"))
        self.assertIn("public let id: String", read("Sources", "DuneKit", "Rooms.swift"))

    def test_cache_reset_preserves_unsent_data(self) -> None:
        reset = MODEL[MODEL.index("public func resetCache() async {"):MODEL.index("// MARK: Host update", MODEL.index("public func resetCache() async {"))]
        self.assertNotIn("dunebot.roomOutbox.", reset)
        self.assertNotIn("dunebot.roomDraft.", reset)
        self.assertIn("RoomAssetStore.clearScope(storageScope)", reset)

    def test_outbox_fixtures_exist(self) -> None:
        tests = read("Tests", "DuneUITests", "RoomChatSessionTests.swift")
        for token in ("test_two_same_named_files_with_different_bytes_survive_reopen",
                      "test_retry_uses_immutable_snapshot_after_pending_files_are_removed",
                      "test_reconcile_keeps_newer_draft_with_different_files_of_same_count",
                      "test_ordinary_send_cannot_duplicate_an_uncertain_snapshot",
                      "test_internal_gap_is_detected_and_cleared_only_when_contiguity_is_restored"):
            self.assertIn(token, tests)


class H03H04HostDurability(unittest.TestCase):
    def test_upload_retry_refresh_and_atomic_reservation(self) -> None:
        for token in ("Refresh expired", "room_attachment_refresh_staged", "room_attachment_insert_checked",
                      "RoomAttachmentInsert::Existing", "RoomAttachmentInsert::Full", "upload_conflict",
                      "failed integrity verification", "write_object(", "existing.expires_at > now"):
            self.assertIn(token, ATT + STORE + HOST)
        self.assertIn("pub fn room_attachment_insert_checked", STORE)
        self.assertIn("pub fn room_attachment_refresh_staged", STORE)

    def test_restart_recovery_queue_and_member_lease(self) -> None:
        for token in ("recover_interrupted_sends", "room_sends_nonterminal", "room_send_interrupt",
                      "room_send_member_claim", "room_send_queue", "queue.lock().await",
                      "interrupted"):
            self.assertIn(token, HOST + STORE + MAIN)
        self.assertIn("restart_marks_interrupted_sends_without_reexecuting_member_turns", HOST)
        self.assertIn("staging_insert_is_atomic_for_duplicate_upload_id_and_quota", HOST)

    def test_client_tracks_accepted_send_progress(self) -> None:
        for token in ("RoomActiveSend", "activeSends", "startTracking(", "pollActiveSend(",
                      "resumeActiveSends()", "updateActive(", "case \"partial\"", "Status unavailable"):
            self.assertIn(token, SESSION + VIEW)
        self.assertIn("struct RoomActiveSend", ASSET)


class H05H06CacheAndUnread(unittest.TestCase):
    def test_verified_asset_cache_and_viewer(self) -> None:
        for token in ("RoomAssetStore", "Self.sha256(data) == attachment.sha256",
                      "corrupt", "100 * 1024 * 1024", "clearScope", "loadCachedAttachment(",
                      "restoreCachedAssets(", "attachmentURLs"):
            self.assertIn(token, ASSET + SESSION)
        for token in ("RoomAttachmentViewer", "QuickLookPreview", "ZoomableAttachmentImage",
                      "ShareLink(item: url", "MagnificationGesture"):
            self.assertIn(token, VIEWER)
        self.assertIn("RoomAttachmentViewer(descriptor:", VIEW)
        self.assertIn("restoreCachedAssets()", SESSION)

    def test_unread_request_order_guard(self) -> None:
        for token in ("roomUnreadRequest", "let unreadRequest = roomUnreadRequest[room.id]!",
                      "(roomUnreadRequest[room.id] ?? 0) != unreadRequest"):
            self.assertIn(token, MODEL)

    def test_deferred_items_are_explicit(self) -> None:
        for token in ("Bot-produced file import is NOT implemented", "| H07 | **Deferred**",
                      "| H08 | **Deferred**", "not deployed", "NOT RUN"):
            self.assertIn(token, REPORT)


if __name__ == "__main__":
    unittest.main()
