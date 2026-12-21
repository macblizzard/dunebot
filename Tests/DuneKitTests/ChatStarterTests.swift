import XCTest
@testable import DuneKit

final class ChatStarterTests: XCTestCase {
    func testAStarterListAlwaysHasThreeDistinctDrafts() {
        for (name, about) in [("Cody", "Lead developer"), ("Oracle", "Research analyst"),
                              ("Scribe", "Notes and meetings"), ("Anika", "Social media")] {
            let starters = ChatStarter.suggestions(bot: name, about: about)
            XCTAssertEqual(starters.count, 3, name)
            XCTAssertEqual(Set(starters.map(\.title)).count, 3, name)
            for starter in starters {
                XCTAssertFalse(starter.title.isEmpty)
                XCTAssertFalse(starter.symbol.isEmpty)
                XCTAssertFalse(starter.draft.isEmpty)
                XCTAssertFalse(starter.draft.lowercased().contains("approve"), "starters only draft")
            }
        }
    }

    func testTheRoleWordsChooseTheCodingAndResearchStarters() {
        let code = ChatStarter.suggestions(bot: "Cody", about: "Lead developer").map(\.title)
        XCTAssertEqual(code.first, "Review recent changes")
        let research = ChatStarter.suggestions(bot: "Oracle", about: "Research analyst").map(\.title)
        XCTAssertEqual(research.first, "Compare my options")
        let notes = ChatStarter.suggestions(bot: "Scribe", about: "Meeting notes").map(\.title)
        XCTAssertEqual(notes.first, "Summarize my notes")
        let general = ChatStarter.suggestions(bot: "Helper", about: nil).map(\.title)
        XCTAssertEqual(general, ["Plan my day", "Compare my options", "Summarize my notes"])
    }
}
