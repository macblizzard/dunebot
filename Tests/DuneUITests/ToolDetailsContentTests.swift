import XCTest
import DuneKit
@testable import DuneUI

final class ToolDetailsContentTests: XCTestCase {
    private func entry(name: String = "terminal",
                       context: String? = "{\"command\":\"cd ~",
                       args: String? = nil,
                       content: String? = nil,
                       text: String = "terminal · echo hi · 0.8s") -> TranscriptEntry {
        TranscriptEntry(id: "tool-1", role: .tool, text: text,
                        tool: TranscriptEntry.ToolDetail(name: name, context: context,
                                                         args: args, content: content))
    }

    func testFullInvocationComesFromArgsNeverTheTruncatedSummary() {
        let full = #"{\n  "command" : "printf 'one\\ntwo\\nthree' | sort",\n  "cwd" : "/tmp"\n}"#
        let content = ToolDetailsContent.make(entry: entry(context: "{\"command\":\"printf 'one…", args: full))
        XCTAssertEqual(content.invocation, full, "the full argument payload is preserved verbatim")
        XCTAssertNotEqual(content.invocation, content.summary, "the summary is never labelled the command")
        XCTAssertEqual(content.copyInvocationText, full)
    }

    func testMissingInvocationIsExplicitAndSummaryStaysALabelledSummary() {
        let content = ToolDetailsContent.make(entry: entry(context: "only a preview"))
        XCTAssertNil(content.invocation)
        XCTAssertEqual(content.invocationPlaceholder, ToolDetailsContent.missingInvocation)
        XCTAssertEqual(content.summary, "only a preview")
    }

    func testOutputUnwrapsJsonAndKeepsRawResultForErrorAndExitDetails() {
        let raw = #"{"output":"one\ntwo\n","exit_code":2,"error":"boom","truncated":true}"#
        let content = ToolDetailsContent.make(entry: entry(content: raw))
        XCTAssertEqual(content.output, "one\ntwo\n")
        XCTAssertEqual(content.rawResult, raw, "raw JSON keeps error/exit fields available")
        XCTAssertEqual(content.exitCode, 2)
        XCTAssertEqual(content.status, .failed)
        XCTAssertTrue(content.notes.contains("truncated"))
        XCTAssertEqual(content.duration, "0.8s", "timing is read from the row summary when present")
        XCTAssertEqual(content.copyOutputText, "one\ntwo\n")
    }

    func testRunningAndCompletedWithoutOutputUseHonestPlaceholders() {
        let running = ToolDetailsContent.make(entry: entry(content: nil), isRunning: true)
        XCTAssertEqual(running.status, .running)
        XCTAssertNil(running.output)
        XCTAssertEqual(running.outputPlaceholder, ToolDetailsContent.runningPlaceholder)
        let done = ToolDetailsContent.make(entry: entry(content: nil), isRunning: false)
        XCTAssertEqual(done.status, .completed)
        XCTAssertEqual(done.outputPlaceholder, ToolDetailsContent.emptyOutputPlaceholder)
        let stripped = entry(name: "terminal", context: nil, args: nil, content: "   \n")
        let empty = ToolDetailsContent.make(entry: stripped)
        XCTAssertNil(empty.output, "whitespace-only output is not presented as content")
        XCTAssertEqual(empty.outputPlaceholder, ToolDetailsContent.emptyOutputPlaceholder)
    }

    func testCancelledAndUnicodeMultilineContentPreserved() {
        let raw = "start\n中段\nend"
        let cancelled = ToolDetailsContent.make(entry: entry(content: raw, text: "terminal · cancelled · 0.2s"))
        XCTAssertEqual(cancelled.status, .cancelled)
        XCTAssertEqual(cancelled.output, raw)
        let unicode = ToolDetailsContent.make(entry: entry(args: "{\"cmd\":\"echo 'héllo 世界'\"}", content: raw))
        XCTAssertEqual(unicode.invocation, "{\"cmd\":\"echo 'héllo 世界'\"}")
        XCTAssertEqual(unicode.output, raw)
    }
}
