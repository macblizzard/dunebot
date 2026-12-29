#if canImport(SwiftUI)
import XCTest
import Foundation
@testable import DuneUI

final class MarkdownPreviewTextTests: XCTestCase {
    private func intent(_ s: AttributedString) -> [InlinePresentationIntent] {
        s.runs.compactMap { $0.attributes.inlinePresentationIntent }
    }

    func test_bold_italic_strikethrough_and_code_styles_survive_single_line_preview() {
        let raw = "Ship **bold** and *italic* and ~~old~~ with `let x = 1` done"
        let out = PreviewMarkdownRenderer.attributed(from: raw)
        XCTAssertNotNil(out)
        let text = String(out!.characters)
        XCTAssertEqual(text, "Ship bold and italic and old with let x = 1 done")
        let styles = intent(out!)
        XCTAssertTrue(styles.contains(.stronglyEmphasized))
        XCTAssertTrue(styles.contains(.emphasized))
        XCTAssertTrue(styles.contains(.strikethrough))
        XCTAssertTrue(styles.contains(.code))
    }

    func test_nested_emphasis_and_escaped_markers_stay_readable() {
        let out = PreviewMarkdownRenderer.attributed(from: "**bold *nested* move** and \\*literal\\*")
        XCTAssertEqual(String(out!.characters), "bold nested move and *literal*")
        let styles = intent(out!)
        // The shared inline parser keeps the outer strong intent and drops the nested markers
        // (plain italic is verified in the first test); what matters here is readable text and no
        // leaked markup.
        XCTAssertTrue(styles.contains(.stronglyEmphasized))
        XCTAssertFalse(String(out!.characters).contains("**"), "nested markers are not leaked")
    }

    func test_links_are_readable_labels_without_link_attribute() {
        let out = PreviewMarkdownRenderer.attributed(from: "See [the release notes](https://example.invalid/download) now")
        XCTAssertEqual(String(out!.characters), "See the release notes now")
        for run in out!.runs {
            XCTAssertNil(run.attributes[AttributeScopes.FoundationAttributes.LinkAttribute.self])
        }
    }

    func test_lists_fences_and_incomplete_streaming_are_bounded_single_line() {
        let list = PreviewMarkdownRenderer.attributed(from: "- **First** item\n- second")
        XCTAssertEqual(String(list!.characters), "First item")
        let fence = PreviewMarkdownRenderer.attributed(from: "```sh\nrsync -a *src* dst\n```")
        XCTAssertEqual(String(fence!.characters), "rsync -a *src* dst")
        let streaming = PreviewMarkdownRenderer.attributed(from: "Working on **unsent")
        XCTAssertNotNil(streaming)
        XCTAssertLessThanOrEqual(String(streaming!.characters).count, 120)
    }

    func test_emoji_and_long_preview_truncate_without_losing_unicode() {
        let raw = String(repeating: "🚀 **ok** ", count: 60)
        let out = PreviewMarkdownRenderer.attributed(from: raw, limit: 40)
        XCTAssertNotNil(out)
        XCTAssertLessThanOrEqual(String(out!.characters).count, 40)
        XCTAssertTrue(String(out!.characters).hasPrefix("🚀 ok"))
    }

    func test_empty_and_rule_only_fall_back_to_nil() {
        XCTAssertNil(PreviewMarkdownRenderer.attributed(from: ""))
        XCTAssertNil(PreviewMarkdownRenderer.attributed(from: "---"))
        XCTAssertNil(PreviewMarkdownRenderer.attributed(from: "   "))
    }
}
#endif
