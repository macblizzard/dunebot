import XCTest
import DuneKit

final class ToolStatusSemanticsTests: XCTestCase {
    func testStatusPhraseAndActivityShareProviderAliases() {
        // `Read` and `bash` arrive in different cases/shapes from different drivers; both the
        // status phrase and the activity word must classify them the same way.
        XCTAssertEqual(ToolPhrase.canonicalName("Read"), "read_file")
        XCTAssertEqual(ToolPhrase.canonicalName("functions.bash"), "terminal")
        XCTAssertEqual(BotAvatarActivity.from(status: "running", toolNames: ["Read"]), .reading)
        XCTAssertEqual(BotAvatarActivity.from(status: "running", toolNames: ["bash"]), .running)
        XCTAssertEqual(BotAvatarActivity.from(status: "running", toolNames: ["functions.Read"]), .reading)
        XCTAssertEqual(BotAvatarActivity.from(status: "running", toolNames: ["WebSearch"]), .searching)
    }

    func testToolPhraseStaysSafeForUnknownAndSecretBearingArguments() {
        let phrase = ToolPhrase.phrase(name: "mystery_tool", input: "{}")
        XCTAssertTrue(phrase.hasPrefix("using "))
        let secret = ToolPhrase.phrase(name: "terminal",
                                       input: #"{"command":"curl -H 'Authorization: Bearer abc123' https://x.test"}"#)
        XCTAssertFalse(secret.contains("abc123"))
    }
}
