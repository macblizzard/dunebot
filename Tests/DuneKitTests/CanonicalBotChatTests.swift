import XCTest
@testable import DuneKit

/// The decision only — no socket, no bridge, no UserDefaults.
///
/// `AppModel.endlessSession(for:)` carries the plan out; these cases pin what the plan may be. The
/// property that matters: a bot whose conversation is the host's canonical `Bot Chat` must open
/// *that* session, because it is the same conversation Desktop, the TUI, cron delivery, bot-to-bot
/// messages and the official app all use. A Dunebot-only id is a conversation nobody else can see.
final class CanonicalBotChatTests: XCTestCase {

    private let canonical = "20261106_165329_293f4b"
    private let legacy = "20260101_120000_aaaaaa"
    private let local = "20260102_090000_bbbbbb"

    // MARK: The host's answer wins

    func testTheHostsCanonicalChatIsOpenedWhateverThePointerSays() {
        let plan = CanonicalBotChat.plan(host: .canonical(canonical), legacy: legacy, local: local)
        XCTAssertEqual(plan.step, .resume(canonical),
                       "the pointer is a cache now: it must not win over the host's registry row")
        XCTAssertTrue(plan.publishCache, "the pointer should be repaired to agree with the host")
    }

    func testTheHostsCanonicalChatIsOpenedWithNoPointerAtAll() {
        let plan = CanonicalBotChat.plan(host: .canonical(canonical), legacy: nil, local: nil)
        XCTAssertEqual(plan.step, .resume(canonical))
    }

    func testAnUnusableHostIdFallsThroughInsteadOfResumingGarbage() {
        let plan = CanonicalBotChat.plan(host: .canonical("not/a/session"), legacy: legacy, local: nil)
        XCTAssertEqual(plan.step, .adopt(legacy),
                       "an id a resume would reject is the same as no answer — adopt what exists")
    }

    // MARK: Adoption — the user's history becomes the shared chat

    func testAnExistingPointerIsAdoptedNotReplaced() {
        let plan = CanonicalBotChat.plan(host: .absent, legacy: legacy, local: local)
        XCTAssertEqual(plan.step, .adopt(legacy),
                       "the bridge's id is at least shared with the other device, so it wins here")
        XCTAssertFalse(plan.publishCache,
                       "the bridge already holds the id it just gave us; writing it back is a no-op")
    }

    func testALocallyKnownConversationIsPublishedWhenThePointerWasRead() {
        let plan = CanonicalBotChat.plan(host: .absent, legacy: nil, local: local)
        XCTAssertEqual(plan.step, .adopt(local))
        XCTAssertTrue(plan.publishCache, "the other device can only adopt what the bridge holds")
    }

    func testADeviceOnlyConversationIsAdoptedToo() {
        let plan = CanonicalBotChat.plan(host: .absent, legacy: nil, local: local)
        XCTAssertEqual(plan.step, .adopt(local),
                       "renaming this one keeps the history the user already has")
    }

    func testNothingAnywhereMeansCreate() {
        let plan = CanonicalBotChat.plan(host: .absent, legacy: nil, local: nil)
        XCTAssertEqual(plan.step, .create)
        XCTAssertTrue(plan.publishCache,
                      "a conversation this device minted cannot already be the answer")
    }

    func testAnUnusablePointerIsIgnored() {
        let plan = CanonicalBotChat.plan(host: .absent, legacy: "  ", local: local)
        XCTAssertEqual(plan.step, .adopt(local))
    }

    // MARK: The host could not be asked

    func testAnUnreachableHostOpensTheCachedConversationAndPublishesNothing() {
        let plan = CanonicalBotChat.plan(host: .unavailable, legacy: nil, local: local)
        XCTAssertEqual(plan.step, .resume(local))
        XCTAssertFalse(plan.publishCache,
                       "a pointer we could not read may exist and must not be clobbered")
    }

    func testAnUnreachableHostStillUsesTheBridgePointer() {
        let plan = CanonicalBotChat.plan(host: .unavailable, legacy: legacy, local: nil)
        XCTAssertEqual(plan.step, .resume(legacy))
        XCTAssertFalse(plan.publishCache)
    }

    func testAnUnreachableHostPrefersTheSharedPointerOverTheDeviceCache() {
        let plan = CanonicalBotChat.plan(host: .unavailable, legacy: legacy, local: local)
        XCTAssertEqual(plan.step, .resume(legacy),
                       "with nothing verifiable, the id the other device shares beats this one's own")
        XCTAssertFalse(plan.publishCache)
    }

    func testAnUnreachableHostWithNothingKnownCreates() {
        let plan = CanonicalBotChat.plan(host: .unavailable, legacy: nil, local: nil)
        XCTAssertEqual(plan.step, .create,
                       "refusing to open a chat because one read failed is worse than minting one")
        XCTAssertTrue(plan.publishCache)
    }

    // MARK: Ids

    func testUsableIdAcceptsStoredKeysAndRefusesPaths() {
        XCTAssertEqual(CanonicalBotChat.usableID(canonical), canonical)
        XCTAssertNil(CanonicalBotChat.usableID(nil))
        XCTAssertNil(CanonicalBotChat.usableID(""))
        XCTAssertNil(CanonicalBotChat.usableID("../../etc/passwd"))
        XCTAssertNil(CanonicalBotChat.usableID(".hidden"))
        XCTAssertNil(CanonicalBotChat.usableID(String(repeating: "a", count: 129)))
    }
}
