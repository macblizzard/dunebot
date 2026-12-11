import XCTest
import DuneKit

/// The Library's preview kind is decided before any bytes are fetched, so this is the one place to
/// pin which files are formatted Markdown and which stay monospaced source.
final class HostFilePreviewTests: XCTestCase {
    private func file(_ name: String, contentType: String? = nil) -> HostFile {
        HostFile(bot: "aria", name: name, size: 10, createdAt: 0, contentType: contentType)
    }

    func test_markdown_is_its_own_preview() {
        for name in ["README.md", "notes.markdown", "docs/Guide.MD"] {
            XCTAssertEqual(file(name).preview, .markdown, name)
        }
    }

    func test_ordinary_text_and_source_stay_monospaced() {
        for name in ["notes.txt", "data.json", "events.log", "main.swift", "page.html"] {
            XCTAssertEqual(file(name).preview, .text, name)
        }
    }

    func test_the_hosts_content_type_can_still_name_markdown() {
        XCTAssertEqual(file("download", contentType: "text/markdown; charset=utf-8").preview,
                       .markdown)
        XCTAssertEqual(file("README", contentType: "text/plain").preview, .text)
    }

    func test_markdown_has_its_own_row_icon() {
        XCTAssertEqual(file("README.md").symbolName, "text.alignleft")
        XCTAssertEqual(file("main.swift").symbolName, "doc.text")
    }
}
