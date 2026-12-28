import XCTest
import DuneKit

final class MarkdownPreviewTests: XCTestCase {
    func testStructuralMarkdownBecomesReadableInlineText() {
        XCTAssertEqual(MarkdownPreview.line("**Done** — updated `config.yml`"), "Done — updated config.yml")
        XCTAssertEqual(MarkdownPreview.line("## Status"), "Status")
        XCTAssertEqual(MarkdownPreview.line("- [Guide](https://example.invalid)"), "Guide")
        XCTAssertEqual(MarkdownPreview.line("> Ready"), "Ready")
        XCTAssertEqual(MarkdownPreview.line("```sh\nrsync -a ~/vault/ ~/backup/\n```"), "rsync -a ~/vault/ ~/backup/")
        XCTAssertEqual(MarkdownPreview.line("1. **First** item"), "First item")
    }

    func testLiteralSyntaxAndNonMarkdownStayIntact() {
        XCTAssertEqual(MarkdownPreview.line("\\*literal\\* stars stay"), "*literal* stars stay")
        XCTAssertEqual(MarkdownPreview.line("my_file.txt and 2 * 3 = 6"), "my_file.txt and 2 * 3 = 6")
        XCTAssertEqual(MarkdownPreview.line("Plain: hello, world! (v2)"), "Plain: hello, world! (v2)")
        XCTAssertEqual(MarkdownPreview.line("![chart](https://example.invalid/a.png)"), "chart")
        XCTAssertEqual(MarkdownPreview.line("![](https://example.invalid/a.png)"), "Image")
    }

    func testEmptyAndMalformedInputsAreGracefulAndBounded() {
        XCTAssertNil(MarkdownPreview.line("   \n\n"))
        XCTAssertEqual(MarkdownPreview.line("**unclosed emphasis"), "**unclosed emphasis", "an unmatched marker stays literal rather than eating words")
        XCTAssertEqual(MarkdownPreview.line("[label](https://example.invalid"), "label")
        let long = String(repeating: "word ", count: 80)
        XCTAssertEqual(MarkdownPreview.line(long, limit: 120)?.count, 120)
        XCTAssertEqual(MarkdownPreview.line("## 🚀 Ready — مرحبا"), "🚀 Ready — مرحبا")
    }
}
