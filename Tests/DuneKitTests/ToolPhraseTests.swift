import XCTest
@testable import DuneKit

final class ToolPhraseTests: XCTestCase {

    func testTheVerbsAndSubjectsOfCommonCalls() {
        XCTAssertEqual(ToolPhrase.phrase(name: "terminal", input: #"{"command":"cd /root/app && npm test -- --watch=false"}"#),
                       "running npm test -- --watch=false")
        XCTAssertEqual(ToolPhrase.phrase(name: "read_file", input: #"{"path":"/root/jobs/app/Sources/Thing.swift"}"#),
                       "reading Thing.swift")
        XCTAssertEqual(ToolPhrase.phrase(name: "write_file", input: #"{"path":"/srv/notes.md"}"#),
                       "writing notes.md")
        XCTAssertEqual(ToolPhrase.phrase(name: "patch", input: #"{"path":"/root/a/b.swift","old_string":"x"}"#),
                       "editing b.swift")
        XCTAssertEqual(ToolPhrase.phrase(name: "web_search", input: #"{"query":"swiftui scroll edge effect"}"#),
                       "searching the web for swiftui scroll edge effect")
        XCTAssertEqual(ToolPhrase.phrase(name: "web_extract", input: #"{"urls":["https://docs.swift.org/swift-book/"]}"#),
                       "reading docs.swift.org")
        XCTAssertEqual(ToolPhrase.phrase(name: "browser_navigate", input: #"{"url":"https://example.com/path"}"#),
                       "opening example.com")
        XCTAssertEqual(ToolPhrase.phrase(name: "execute_code", input: #"{"code":"print(1)"}"#),
                       "running code")
        XCTAssertEqual(ToolPhrase.phrase(name: "search_files", input: #"{"pattern":"WorkingStatus"}"#),
                       "searching files for WorkingStatus")
    }

    func testHarnessAliasesFoldOntoTheOneName() {
        XCTAssertEqual(ToolPhrase.phrase(name: "bash", input: #"{"command":"ls -la"}"#), "running ls -la")
        XCTAssertEqual(ToolPhrase.phrase(name: "Read", input: #"{"file_path":"/a/b/c.md"}"#), "reading c.md")
        XCTAssertEqual(ToolPhrase.phrase(name: "Glob", input: #"{"pattern":"*.swift"}"#), "searching files for *.swift")
        XCTAssertEqual(ToolPhrase.phrase(name: "WebSearch", input: #"{"query":"swift"}"#), "searching the web for swift")
    }

    func testSudoStaysAndPathsBecomeTheirLastPart() {
        XCTAssertEqual(ToolPhrase.phrase(name: "bash", input: #"{"command":"sudo -u app ./bin/migrate --dry-run"}"#),
                       "running sudo -u app migrate --dry-run")
    }

    func testASecretNeverReachesTheStatusRow() {
        let phrase = ToolPhrase.phrase(name: "terminal",
                                       input: #"{"command":"curl -H 'Authorization: Bearer abcdef1234567890' https://api.example.com/v1/items"}"#)
        XCTAssertFalse(phrase.contains("abcdef1234567890"), phrase)
        XCTAssertTrue(phrase.contains("Bearer ***"), phrase)
        let token = ToolPhrase.phrase(name: "terminal", input: #"{"command":"api_key=supersecretvalue ./run"}"#)
        XCTAssertFalse(token.contains("supersecretvalue"), token)
    }

    func testACallStillStreamingInIsStillReadable() {
        // Cut-short JSON: the tolerant scan finds the command.
        XCTAssertEqual(ToolPhrase.phrase(name: "terminal", input: #"{"command":"npm run build"#),
                       "running npm run build")
    }

    func testLongSubjectsAreCutAtTheLimit() {
        let long = String(repeating: "a", count: 80)
        let phrase = ToolPhrase.phrase(name: "web_search", input: #"{"query":"\#(long)"}"#)
        XCTAssertLessThanOrEqual(phrase.count, ToolPhrase.subjectLimit + "searching the web for ".count + 1, phrase)
        XCTAssertTrue(phrase.hasSuffix("…"), phrase)
    }

    func testAMultiTaskHandoffNamesItsCount() {
        let input = #"{"tasks":[{"goal":"one"},{"goal":"two"},{"goal":"three"}]}"#
        XCTAssertEqual(ToolPhrase.phrase(name: "delegate_task", input: input), "handing off 3 tasks")
        XCTAssertEqual(ToolPhrase.phrase(name: "delegate_task", input: #"{"tasks":[{"goal":"audit the crash logs"}]}"#),
                       "handing off audit the crash logs")
    }
}
