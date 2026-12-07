"""A picture a bot sends draws as a thumbnail, on either device, in either role.

Reported 2026-11-29: "when a bot sends me any images, it comes as an attachment but i want it to
come as proper thumbnails which on tapping or clicking i should be able to see in the viewer that we
already have for viewing my attached images".

The bug was a role where it had no business being. There are **two** shapes a bot's picture arrives
in, and both fell through to something that was not a thumbnail:

  * a **workspace link** in the reply — `/v1/workspace/{profile}/file?path=…/shot.png`. It was
    scanned, taken out of the prose, and drawn as an `AttachmentFileRow`: a file chip with a photo
    glyph. A `.png` went down the *doc* path because the row's code only asked "is this a link",
    never "is this a picture";
  * an **`@image:` line** — the shape the engine already writes into a stored prompt. Only a
    `.user` row ever parsed one (`resolveReferencedAttachments` was guarded on the role), so on a
    bot's row it stayed a raw path in the bubble and no renderer saw it at all.

And a third place decided it again: the `ImageViewer` sheet lived inside `userRow`, so even if a
bot's row had produced a thumbnail, its press had nothing to present.

What must stay true:
  1. the parse is role-free — a bot's reply and a tool's result parse with the same functions;
  2. a picture from any role draws through the one thumbnail view, at the one size, opening the one
     viewer;
  3. a document from a bot stays a chip — a PDF is not a thumbnail and must not become one;
  4. the bytes are keyed by profile + reference, never by the bare name.

A guard cannot see a compile; this file reads source. The behaviour it describes is compiled by
CI's macOS job and proved in `Tests/DuneKitTests/BotReplyAttachmentTests.swift`.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

KIT = ROOT / "Sources" / "DuneKit"
ATTACHMENTS = KIT / "MessageAttachments.swift"
FILES = KIT / "AttachmentFiles.swift"

UI = ROOT / "Sources" / "DuneUI" / "ReferenceAttachmentsView.swift"
THUMBNAIL = ROOT / "Sources" / "DuneUI" / "AttachmentPictureThumbnail.swift"

MAC_ROW = ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptRowView.swift"
MOBILE_ROW = ROOT / "Apps" / "DuneMobile" / "Views" / "MobileTranscript.swift"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def code(text: str) -> str:
    """Source with comments removed — a guard that matches a comment has guarded nothing."""
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    text = re.sub(r"(?m)^\s*//.*$", "", text)
    return text


def member(text: str, signature: str) -> str:
    """One member, from its signature to the closing brace that ends it."""
    start = text.index(signature)
    return text[start:][: text[start:].index("\n    }") + 1]


class AReplyNamesAPictureTheWayTheOwnerDoes(unittest.TestCase):
    """The parser is one function, and it does not know whose row it is."""

    def setUp(self) -> None:
        self.source = code(read(ATTACHMENTS))

    def test_there_is_one_parse_for_a_bot_reply(self) -> None:
        self.assertIn(
            "public static func replyAttachments(in text: String) -> MessageAttachmentScan",
            self.source)

    def test_the_parse_has_no_role_in_it(self) -> None:
        # The whole bug, in one assertion: nothing in this parser may ask what role the row has.
        body = member(self.source, "public static func replyAttachments(in text: String)")
        self.assertNotIn("role", body.lower())
        self.assertIn("WorkspaceLinkScan.scan(references.body)", body)

    def test_both_shapes_become_the_same_attachment(self) -> None:
        # The `@image:` line (a stored reference) and the workspace link (the bot's own file) both
        # come out of the same function, so the renderer never learns which one it was.
        body = member(self.source, "public static func replyAttachments(in text: String)")
        self.assertIn("let references = attachments(in: text)", body)
        self.assertIn("for link in links.links where link.location.kind.isImage", body)
        self.assertIn("found.append(MessageAttachment(link: link))", body)

    def test_only_pictures_are_collected(self) -> None:
        # A PDF keeps the chip row the reply already drew for it. The filter is by type, not by
        # name and not by role.
        self.assertIn("where link.location.kind.isImage", self.source)

    def test_a_link_carries_its_own_route(self) -> None:
        body = member(self.source, "public init(link: WorkspaceFileLink)")
        self.assertIn("hostLocation: location", body)
        self.assertIn("kind: location.kind.isImage ? .image : .file", body)

    def test_the_cache_key_is_still_profile_plus_reference(self) -> None:
        self.assertIn("hostLocation ?? .reference(profile: profile, path: path)",
                      member(self.source, "public func location(profile: String)"))
        self.assertIn("location(profile: profile).cacheKey",
                      member(self.source, "public func cacheKey(profile: String)"))
        # The reader asks the attachment for the route; it never builds one by hand.
        reader = member(self.source, "public static func bytes(for attachment: MessageAttachment,")
        self.assertIn("fetch(attachment.location(profile: profile))", reader)
        self.assertNotIn(".reference(profile: profile, path: attachment.path)", reader)


class EveryRoleParsesIt(unittest.TestCase):
    """The resolver stopped asking `role == .user`."""

    def setUp(self) -> None:
        self.shells = {"mac": code(read(MAC_ROW)), "ios": code(read(MOBILE_ROW))}

    def test_neither_shell_gates_the_parse_on_the_user_role(self) -> None:
        for name, shell in self.shells.items():
            resolver = member(shell, "private func resolveReferencedAttachments() async {")
            self.assertNotIn("entry.role == .user", resolver,
                             f"{name}: the parse is still gated on the owner's role")
            self.assertIn("case .assistant, .tool:", resolver,
                          f"{name}: a bot's answer and a tool's result both parse")
            self.assertIn("MessageRefs.replyAttachments(in: text)", resolver)

    def test_the_owner_path_is_unchanged(self) -> None:
        for name, shell in self.shells.items():
            resolver = member(shell, "private func resolveReferencedAttachments() async {")
            self.assertIn("MessageRefs.attachments(in: entry.text).attachments", resolver,
                          f"{name}: the owner's references still parse exactly as before")

    def test_the_parse_is_still_off_the_main_actor(self) -> None:
        for name, shell in self.shells.items():
            resolver = member(shell, "private func resolveReferencedAttachments() async {")
            self.assertIn("Task.detached", resolver, f"{name}: a body pass must not parse")


class BothRolesDrawItAsAThumbnail(unittest.TestCase):
    """The assistant row and the tool row both hand their pictures to the one renderer."""

    def setUp(self) -> None:
        self.shells = {"mac": code(read(MAC_ROW)), "ios": code(read(MOBILE_ROW))}

    def test_the_assistant_row_draws_the_shared_view(self) -> None:
        for name, shell in self.shells.items():
            assistant = member(shell, "private var assistantRow: some View {" if name == "mac"
                               else "private var assistant: some View {")
            self.assertIn("ReferenceAttachmentsView(", assistant,
                          f"{name}: a bot's picture never reaches the thumbnail renderer")
            self.assertIn("attachments: resolvedAttachments", assistant)

    def test_the_tool_row_draws_the_shared_view_too(self) -> None:
        for name, shell in self.shells.items():
            tool = member(shell, "private var toolRow: some View {" if name == "mac"
                          else "private var toolResult: some View {")
            self.assertIn("ReferenceAttachmentsView(", tool,
                          f"{name}: a picture a tool saved is still a chip / a path")
            self.assertIn("onOpenImage: showPicture", tool,
                          f"{name}: the tool row's picture must open the viewer")

    def test_the_doc_row_is_the_only_row_a_bot_file_gets(self) -> None:
        # The chip is still a chip: a picture is filtered *out* of the file rows, and nothing else
        # is. If this filter ever disappears, a bot's screenshot is a chip again.
        for name, shell in self.shells.items():
            rows = member(shell, "private func replyFileRows(_ links: [WorkspaceFileLink]) -> some View {")
            self.assertIn("let files = links.filter { !$0.location.kind.isImage }", rows,
                          f"{name}: pictures must leave the chip path")
            self.assertIn("AttachmentFileRow(name: link.name", rows,
                          f"{name}: a document from a bot is still a named row")


class TheThumbnailIsTheOwnersOwn(unittest.TestCase):
    """One size, one radius, one glyph — taken from the box the owner's sends already use."""

    def setUp(self) -> None:
        self.metrics = code(read(THUMBNAIL))

    def test_the_metrics_are_one_table(self) -> None:
        self.assertIn("public enum AttachmentThumbnailMetrics", self.metrics)
        self.assertIn("public static let side: CGFloat", self.metrics)
        self.assertIn("public static let cornerRadius: CGFloat", self.metrics)

    def test_the_renderer_defaults_to_that_box(self) -> None:
        view = code(read(UI))
        self.assertIn("thumbnailWidth: CGFloat = AttachmentThumbnailMetrics.side", view)
        self.assertIn("thumbnailHeight: CGFloat = AttachmentThumbnailMetrics.side", view)
        self.assertIn("thumbnailCornerRadius: CGFloat = AttachmentThumbnailMetrics.cornerRadius", view)
        # No renderer keeps numbers of its own.
        self.assertNotIn("thumbnailWidth: CGFloat = 240", view)

    def test_the_mac_draws_its_own_pictures_through_the_same_view(self) -> None:
        mac = code(read(MAC_ROW))
        body = member(mac, "private func imageThumbnail(_ attachment: SentAttachment, picture: Image)")
        self.assertIn("AttachmentPictureThumbnail(image: picture", body)
        # The old hand-rolled 96×96 / radius 8 drawing is gone: one drawing, not two that can drift.
        self.assertNotIn("clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))", body)

    def test_the_mac_never_decodes_a_picture_in_a_body_pass(self) -> None:
        # The row's body runs about 25 times a second while a turn streams, and `NSImage(data:)`
        # there decoded the full-size picture in SwiftUI's image preparation while the transaction
        # waited — the 100 % CPU report of 2026-12-07. The cache decodes once, downsampled, outside
        # the body; the row only asks for the result.
        mac = code(read(MAC_ROW))
        self.assertNotIn("NSImage(data:", mac)
        self.assertIn("AttachmentThumbnailImages.image(", mac)

    def test_a_picture_is_a_button_that_opens_the_image(self) -> None:
        view = code(read(UI))
        self.assertIn("Button { onOpenImage(attachment, data) }", view)


class TheViewerIsTheSameOne(unittest.TestCase):
    """A picture a bot sent opens the viewer the owner's own pictures open."""

    def test_the_mac_viewer_belongs_to_the_row_and_not_to_one_role(self) -> None:
        mac = code(read(MAC_ROW))
        self.assertIn(".sheet(item: $viewingImage)", member(mac, "var body: some View {"),
                      "the viewer must sit on the row, so any role can present it")
        self.assertNotIn(".sheet(item: $viewingImage)", member(mac, "private var userRow: some View {"))

    def test_the_mac_shows_a_reference_in_that_viewer(self) -> None:
        mac = code(read(MAC_ROW))
        body = member(mac, "private func showPicture(_ reference: MessageAttachment, data: Data)")
        self.assertIn("viewingImage = ViewedGallery(items: [ImageViewer.Item(data: data, name: reference.name)]",
                      body)

    def test_the_phone_shows_a_reference_in_that_viewer(self) -> None:
        ios = code(read(MOBILE_ROW))
        body = member(ios, "private func showPicture(_ reference: MessageAttachment, data: Data)")
        self.assertIn("viewingImage = ViewedGallery(", body)
        self.assertIn(".fullScreenCover(item: $viewingImage)", ios)


class AFailureStillSaysSo(unittest.TestCase):
    def test_a_picture_that_cannot_be_fetched_is_named(self) -> None:
        view = code(read(UI))
        self.assertIn("failures[attachment.id] = Self.reason(for: error)", view)
        self.assertIn("ReferenceUnavailableChip(name: attachment.name", view)


if __name__ == "__main__":
    unittest.main()
