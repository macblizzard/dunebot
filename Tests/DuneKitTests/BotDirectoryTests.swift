import XCTest
@testable import DuneKit

/// The bot row's derived fields that do not need the host.
///
/// The directory itself is now read from the host's bot routes; what survives from the
/// profile-list decoder tests is the avatar rule, which is derived rather than sent.
final class BotDirectoryTests: XCTestCase {

    func testBotInitialsSurviveHyphenatedProfileNames() {
        XCTAssertEqual(Bot(id: "night-ops").avatarInitials, "NO")
        XCTAssertEqual(Bot(id: "assistant").avatarInitials, "A")
        XCTAssertEqual(Bot(id: "c").avatarInitials, "C")
    }
}
