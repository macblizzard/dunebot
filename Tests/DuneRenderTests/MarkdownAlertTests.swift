import XCTest
@testable import DuneRender

final class MarkdownAlertTests: XCTestCase {

    func testIndentedQuotesAndAlertContinuations() {
        let blocks = IncrementalMarkdown.parse("Intro\n   > quoted\n > [!NOTE]\n  > one\n   >\n > two\nAfter")
        XCTAssertEqual(blocks, [
            .paragraph("Intro"), .quote("quoted"),
            .alert(kind: .note, text: "one\n\ntwo"), .paragraph("After"),
        ])
        XCTAssertEqual(IncrementalMarkdown.parse("    > text"), [.paragraph("> text")])
    }

    func testANoteCalloutIsOneAlertBlockWithItsBody() {
        let blocks = IncrementalMarkdown.parse("Before.\n\n> [!NOTE]\n> The deploy waits for CI.\n> It takes ten minutes.\n\nAfter.")
        XCTAssertEqual(blocks, [
            .paragraph("Before."),
            .alert(kind: .note, text: "The deploy waits for CI.\nIt takes ten minutes."),
            .paragraph("After."),
        ])
    }

    func testEveryKindIsRecognisedWhateverTheCase() {
        for kind in MarkdownAlertKind.allCases {
            let marker = kind.rawValue.uppercased()
            let blocks = IncrementalMarkdown.parse("> [!\(marker)]\n> body")
            XCTAssertEqual(blocks, [.alert(kind: kind, text: "body")], marker)
        }
    }

    func testAnAlertIsNotProse() {
        XCTAssertFalse(Block.alert(kind: .warning, text: "careful").isProse)
        XCTAssertEqual(BlockText.plainText(for: .alert(kind: .warning, text: "**careful**")), "careful")
    }

    func testAnUnknownMarkerAndAPlainQuoteStayQuotes() {
        XCTAssertEqual(IncrementalMarkdown.parse("> [!UNKNOWN]\n> text"), [.quote("[!UNKNOWN]"), .quote("text")])
        XCTAssertEqual(IncrementalMarkdown.parse("> just a quote"), [.quote("just a quote")])
    }

    func testAnUnclosedAlertWhileStreamingKeepsTheBodyItHas() {
        var md = IncrementalMarkdown()
        md.append("> [!TIP]\n> Use the small build.")
        XCTAssertEqual(md.blocks, [.alert(kind: .tip, text: "Use the small build.")])
        md.append("\n\nNext paragraph.")
        XCTAssertEqual(md.blocks, [
            .alert(kind: .tip, text: "Use the small build."),
            .paragraph("Next paragraph."),
        ])
    }
}
