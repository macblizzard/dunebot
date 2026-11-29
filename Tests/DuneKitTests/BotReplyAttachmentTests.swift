import Foundation
import XCTest
@testable import DuneKit

/// A picture a bot sends is a picture before it is a reply.
///
/// Reported 2026-11-29: "when a bot sends me any images, it comes as an attachment but i want it to
/// come as proper thumbnails which on tapping or clicking i should be able to see in the viewer".
///
/// A bot's picture reaches the transcript in one of two shapes, and the parser below is the one
/// place both are turned into the attachment the renderer draws:
///
///   * `@image:/…/upload_a.png` — the reference a stored prompt carries, which a bot's reply can
///     quote too;
///   * `/v1/workspace/cody/file?path=shots/shot.png` — a link to the bot's own workspace.
///
/// What is proved here is the part a UI guard cannot: that the shapes parse on a *bot's* row, that
/// the route travels with the attachment (so a workspace picture is fetched from the workspace and
/// a reference from the reference route), and that a document stays a document.
final class BotReplyAttachmentTests: XCTestCase {

    private let profile = "cody"

    override func setUp() {
        super.setUp()
        AttachmentByteCache.removeAll()
    }

    // MARK: A linked picture

    func testAReplyThatLinksAPictureParsesAsAnImage() {
        let link = "/v1/workspace/cody/file?path=shots/shot.png&size=20480"
        let scan = MessageRefs.replyAttachments(in: "here it is\n\(link)")

        XCTAssertEqual(scan.attachments.count, 1)
        let picture = scan.attachments[0]
        XCTAssertTrue(picture.isImage, "a .png link is a picture, not a file")
        XCTAssertEqual(picture.name, "shot.png")
        XCTAssertEqual(picture.size, 20480, "the link's own size is the row's size")
        XCTAssertEqual(picture.hostLocation, .workspaceFile(profile: profile, path: "shots/shot.png"),
                       "a bot's file is served by the workspace route, not the reference route")
    }

    func testTheLinkLeavesTheWords() {
        let link = "/v1/workspace/cody/file?path=shots/shot.png"
        let scan = MessageRefs.replyAttachments(in: "here it is\n\(link)")
        XCTAssertEqual(scan.body, "here it is",
                       "a 90-character URL in the middle of a sentence is not prose")
    }

    func testTheRouteThatIsUsedIsTheOneTheLinkNamed() {
        let link = "/v1/workspace/cody/file?path=shots/shot.png"
        guard let picture = MessageRefs.replyAttachments(in: link).attachments.first else {
            return XCTFail("a linked picture must parse")
        }
        XCTAssertEqual(picture.location(profile: profile),
                       .workspaceFile(profile: profile, path: "shots/shot.png"))
        XCTAssertNotEqual(picture.location(profile: profile),
                          .reference(profile: profile, path: "shots/shot.png"),
                          "the workspace route and the reference route are different files")
    }

    // MARK: A quoted reference

    func testAReplyThatQuotesAnImageReferenceParsesAsAnImage() {
        let path = "/root/.dunebot/profiles/cody/images/upload_bot.png"
        let scan = MessageRefs.replyAttachments(in: "saved it\n@image:\(path)")

        XCTAssertEqual(scan.attachments.count, 1)
        XCTAssertEqual(scan.attachments[0].kind, .image)
        XCTAssertEqual(scan.attachments[0].name, "upload_bot.png")
        XCTAssertEqual(scan.body, "saved it", "the reference is bookkeeping, not a sentence")
        XCTAssertEqual(scan.attachments[0].location(profile: profile),
                       .reference(profile: profile, path: path),
                       "with no link the reference route is the one it always was")
    }

    func testAReplyMayCarryBothShapesAtOnce() {
        let reference = "@image:/root/.dunebot/profiles/cody/images/upload_one.png"
        let link = "/v1/workspace/cody/file?path=shots/two.png"
        let scan = MessageRefs.replyAttachments(in: "two of them\n\(reference)\n\(link)")

        XCTAssertEqual(scan.attachments.map(\.name), ["upload_one.png", "two.png"])
        XCTAssertEqual(scan.body, "two of them")
    }

    // MARK: A document stays a document

    func testAFileReferenceFromABotStaysAFile() {
        let scan = MessageRefs.replyAttachments(
            in: "the report\n@file:.dunebot/profiles/cody/attachments/report.pdf")
        XCTAssertEqual(scan.attachments.count, 1)
        XCTAssertEqual(scan.attachments[0].kind, .file)
        XCTAssertFalse(scan.attachments[0].isImage, "a PDF is not something a thumbnail can be")
    }

    func testALinkedDocumentIsNotCollectedAsAPicture() {
        // The doc keeps the row the reply already draws for it (`replyFileRows`), so this parse
        // leaves it alone rather than turning it into a thumbnail.
        let link = "/v1/workspace/cody/file?path=reports/q4.pdf"
        let scan = MessageRefs.replyAttachments(in: "here is the report\n\(link)")
        XCTAssertTrue(scan.attachments.isEmpty)
        XCTAssertEqual(scan.body, "here is the report")

        // And the link itself still parses as a file when the row asks for it directly.
        let attachment = MessageAttachment(link: WorkspaceFileLink(text: link)!)
        XCTAssertEqual(attachment.kind, .file)
        XCTAssertEqual(attachment.name, "q4.pdf")
    }

    // MARK: The same parse, whatever role

    func testAToolResultParsesWithTheSameFunctionAsAnAnswer() {
        // A tool's result is a string like any reply's; nothing in the parser asks for a role.
        let path = "/root/.dunebot/profiles/cody/images/upload_tool.png"
        let scan = MessageRefs.replyAttachments(in: "exit 0\n@image:\(path)")
        XCTAssertEqual(scan.attachments.first?.name, "upload_tool.png")
        XCTAssertTrue(scan.attachments.first?.isImage == true)
    }

    func testAStoredAssistantRowKeepsItsPicturesOutOfItsText() {
        // The row's prose comes from the same scan, so the path is never printed as a sentence —
        // on any role. `displayText` stays the owner's rule and is not touched by this.
        let path = "/root/.dunebot/profiles/cody/images/upload_answer.png"
        let entry = TranscriptEntry(id: "1", role: .assistant, text: "look\n@image:\(path)")
        let scan = MessageRefs.replyAttachments(in: entry.text)
        XCTAssertEqual(scan.body, "look")
        XCTAssertEqual(scan.attachments.first?.kind, .image)
    }

    // MARK: The cache

    func testTheCacheKeyIsProfilePlusReferenceForEitherRoute() {
        // A link names its own profile and path, so the key is that profile's fingerprint of that
        // path — the same key the library's own fetch would write.
        let link = "/v1/workspace/cody/file?path=shots/shot.png"
        let picture = MessageAttachment(link: WorkspaceFileLink(text: link)!)
        XCTAssertEqual(picture.cacheKey(profile: profile),
                       AttachmentLocation.workspaceFile(profile: profile, path: "shots/shot.png").cacheKey)

        // A reference has no profile of its own: the row supplies it, and two profiles may hold the
        // same name without ever sharing a byte.
        let reference = MessageAttachment(id: "x", kind: .image, path: "images/a.png", name: "a.png")
        XCTAssertEqual(reference.cacheKey(profile: "cody"),
                       AttachmentLocation.reference(profile: "cody", path: "images/a.png").cacheKey)
        XCTAssertNotEqual(reference.cacheKey(profile: "cody"), reference.cacheKey(profile: "jason"),
                          "two profiles may hold the same name; they are different files")
    }

    func testTheReaderFetchesFromTheRouteTheAttachmentNames() async throws {
        // A unique path per run: the disk cache outlives a test process, and this test is about the
        // *request*, not about what may already be cached for a name someone else used.
        let path = "shots/\(UUID().uuidString).png"
        let link = "/v1/workspace/cody/file?path=\(path)"
        let picture = MessageAttachment(link: WorkspaceFileLink(text: link)!)
        let file = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString)
            .appendingPathExtension("png")
        try Data([1, 2, 3]).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }

        let seen = Box<AttachmentLocation?>(nil)
        let data = try await AttachmentReferenceReader.bytes(for: picture, profile: profile) { location in
            seen.value = location
            return file
        }

        XCTAssertEqual(data, Data([1, 2, 3]))
        XCTAssertEqual(seen.value, .workspaceFile(profile: profile, path: path),
                       "a bot's linked picture is asked for over the workspace route")
        XCTAssertEqual(AttachmentByteCache.data(for: picture.cacheKey(profile: profile)), data)
    }
}

/// A tiny reference box, so a `@Sendable`-free closure can record what it was asked for.
private final class Box<Value>: @unchecked Sendable {
    var value: Value
    init(_ value: Value) { self.value = value }
}
