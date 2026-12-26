import XCTest
@testable import DuneRender

final class IncrementalMarkdownTests: XCTestCase {

    func testIndentedHeadingsInterruptParagraphs() {
        for spaces in 0...3 {
            let indent = String(repeating: " ", count: spaces)
            XCTAssertEqual(IncrementalMarkdown.parse("Intro\n\(indent)## Setup"),
                           [.paragraph("Intro"), .heading(level: 2, text: "Setup")])
        }
        XCTAssertEqual(IncrementalMarkdown.parse("    ## Setup"), [.paragraph("## Setup")])
        XCTAssertEqual(IncrementalMarkdown.parse("  #123"), [.paragraph("#123")])
    }

    func testTabbedBulletsInterruptParagraph() {
        let blocks = IncrementalMarkdown.parse("Intro\n-\tone\n*\ttwo\n+\tthree\n+1")
        XCTAssertEqual(blocks, [.paragraph("Intro"), .bullet("one"), .bullet("two"), .bullet("three"), .paragraph("+1")])
    }

    func testWindowsLineEndingsKeepStreamingOffsets() {
        var md = IncrementalMarkdown()
        md.append("## Café\r\n---\r\n- fir")
        md.append("st\r\n- second")
        XCTAssertEqual(md.blocks, [
            .heading(level: 2, text: "Café"), .rule,
            .bullet("first"), .bullet("second"),
        ])
    }

    func testIndentedNumberedStepsInterruptParagraph() {
        let blocks = IncrementalMarkdown.parse("Steps\n 1. One\n  2. Two\n   10. Ten\n    11. Text")
        XCTAssertEqual(blocks, [
            .paragraph("Steps"), .numbered(index: 1, text: "One"),
            .numbered(index: 2, text: "Two"), .numbered(index: 10, text: "Ten"),
            .paragraph("11. Text"),
        ])
    }

    func testParagraphAndBullets() {
        let blocks = IncrementalMarkdown.parse("Backup is good.\n\n- a.md\n- b.md")
        XCTAssertEqual(blocks, [
            .paragraph("Backup is good."),
            .bullet("a.md"),
            .bullet("b.md"),
        ])
    }

    func testIndentedRulesTakePrecedenceOverBullets() {
        XCTAssertEqual(IncrementalMarkdown.parse("Before\n ---\n  ___\n   * * *\nAfter"),
                       [.paragraph("Before"), .rule, .rule, .rule, .paragraph("After")])
        XCTAssertEqual(IncrementalMarkdown.parse("    ---"), [.paragraph("---")])
    }

    func testRepeatedAndSpacedRuleMarkers() {
        let blocks = IncrementalMarkdown.parse("Before\n----\n___\n* * *\nAfter")
        XCTAssertEqual(blocks, [.paragraph("Before"), .rule, .rule, .rule, .paragraph("After")])
        XCTAssertEqual(IncrementalMarkdown.parse("--*"), [.paragraph("--*")])
        XCTAssertEqual(IncrementalMarkdown.parse("- item"), [.bullet("item")])
    }

    func testRuleWithTrailingWhitespace() {
        var md = IncrementalMarkdown()
        md.append("---  \n***\t\nAfter")
        XCTAssertEqual(md.blocks, [.rule, .rule, .paragraph("After")])
        XCTAssertEqual(IncrementalMarkdown.parse("--- text"), [.paragraph("--- text")])
    }

    func testIndentedBulletsInterruptParagraph() {
        let blocks = IncrementalMarkdown.parse("Intro\n - one\n  * two\n   + three\n    - text")
        XCTAssertEqual(blocks, [
            .paragraph("Intro"), .bullet("one"), .bullet("two"), .bullet("three"),
            .paragraph("- text"),
        ])
    }

    func testPlusBulletsInterruptParagraph() {
        let blocks = IncrementalMarkdown.parse("Files\n+ a.md\n+ b.md\n+1")
        XCTAssertEqual(blocks, [.paragraph("Files"), .bullet("a.md"), .bullet("b.md"), .paragraph("+1")])
    }

    func testIssueReferencesStayLiteral() {
        for literal in ["#123 resolved", "#release", "####### text"] {
            XCTAssertEqual(IncrementalMarkdown.parse(literal), [.paragraph(literal)])
        }
        XCTAssertEqual(IncrementalMarkdown.parse("##\tDetails"), [.heading(level: 2, text: "Details")])
    }

    func testOptionalClosingHeadingHashes() {
        for (line, title) in [("## Setup ###  ", "Setup"), ("## Setup\t#", "Setup"),
                              ("## C#", "C#"), ("## Release #2", "Release #2"), ("## ###", "")] {
            XCTAssertEqual(IncrementalMarkdown.parse(line), [.heading(level: 2, text: title)])
        }
    }

    func testHeadingAndRule() {
        let blocks = IncrementalMarkdown.parse("## Files\n---\ntext")
        XCTAssertEqual(blocks.first, .heading(level: 2, text: "Files"))
        XCTAssertTrue(blocks.contains(.rule))
    }

    func testIndentedOpeningFenceDedentsOnlyMatchingSpaces() {
        for indent in [" ", "  ", "   "] {
            var md = IncrementalMarkdown()
            md.append("Before\n\(indent)```text\n\(indent)first\n\(indent)  second\nthird\n")
            md.append("```\nAfter")
            XCTAssertEqual(md.blocks, [
                .paragraph("Before"),
                .code(language: "text", body: "first\n  second\nthird", closed: true),
                .paragraph("After"),
            ])
        }
    }

    func testIndentedClosingFenceKeepsFollowingProseSeparate() {
        for spaces in 1...3 {
            var md = IncrementalMarkdown()
            md.append("```swift\n    ```\n")
            md.append(String(repeating: " ", count: spaces) + "```\t\nAfter")
            XCTAssertEqual(md.blocks, [
                .code(language: "swift", body: "    ```", closed: true),
                .paragraph("After"),
            ])
        }
    }

    func testLongFenceContainsShorterFences() {
        var md = IncrementalMarkdown()
        let sample = "```swift\nlet x = 1\n```\n````text"
        md.append("````md\n" + sample + "\n")
        XCTAssertEqual(md.blocks, [.code(language: "md", body: sample, closed: false)])
        md.append("````` \nAfter")
        XCTAssertEqual(md.blocks, [
            .code(language: "md", body: sample, closed: true),
            .paragraph("After"),
        ])
    }

    func testTildeFenceKeepsBackticksAndShorterRunsLiteral() {
        var md = IncrementalMarkdown()
        let sample = "````\n~~~\nlast"
        md.append("~~~~text\n" + sample + "\n")
        XCTAssertEqual(md.blocks, [.code(language: "text", body: sample, closed: false)])
        md.append("~~~~\nAfter")
        XCTAssertEqual(md.blocks, [
            .code(language: "text", body: sample, closed: true),
            .paragraph("After"),
        ])
    }

    func testFencedCodeKeepsLeadingBlankLines() {
        var md = IncrementalMarkdown()
        md.append("```swift\n\n\nlet x = 1\n")
        XCTAssertEqual(md.blocks, [.code(language: "swift", body: "\n\nlet x = 1", closed: false)])
        md.append("```\n")
        XCTAssertEqual(md.blocks, [.code(language: "swift", body: "\n\nlet x = 1", closed: true)])
    }

    func testStreamingCodeFenceStaysOpen() {
        var md = IncrementalMarkdown()
        md.append("```swift\nlet x = 1\n")
        XCTAssertEqual(md.blocks.count, 1)
        guard case .code(let lang, let body, let closed) = md.blocks[0] else { return XCTFail() }
        XCTAssertEqual(lang, "swift")
        XCTAssertEqual(body, "let x = 1")
        XCTAssertFalse(closed, "an unclosed fence while streaming must be marked unclosed")

        md.append("```\n")
        guard case .code(_, _, let nowClosed) = md.blocks[0] else { return XCTFail() }
        XCTAssertTrue(nowClosed)
    }

    func testAppendReportsOnlyChangedBlocks() {
        var md = IncrementalMarkdown()
        md.append("Hello")
        XCTAssertEqual(md.blocks, [.paragraph("Hello")])
        let changed = md.append(" world")
        XCTAssertEqual(changed, [0], "only the live paragraph is re-emitted, not the whole transcript")
        XCTAssertEqual(md.blocks, [.paragraph("Hello world")])
    }

    func testTabSeparatedStepsInterruptParagraph() {
        XCTAssertEqual(IncrementalMarkdown.parse("Steps\n  12.\tPick A | B"),
                       [.paragraph("Steps"), .numbered(index: 12, text: "Pick A | B")])
    }

    func testNumberedList() {
        XCTAssertEqual(IncrementalMarkdown.parse("0000000001. Record"), [.paragraph("0000000001. Record")])
        XCTAssertEqual(IncrementalMarkdown.parse("123456789. Last"), [.numbered(index: 123456789, text: "Last")])
        XCTAssertEqual(IncrementalMarkdown.parse("1. one\n2. two"),
                       [.numbered(index: 1, text: "one"), .numbered(index: 2, text: "two")])
    }

    func testQuote() {
        XCTAssertEqual(IncrementalMarkdown.parse("> because it deletes"), [.quote("because it deletes")])
    }

    // MARK: Incremental contract

    func testIncrementalBlocksAlwaysMatchAFullParse() {
        var md = IncrementalMarkdown()
        let chunks = [
            "# Title\n\n",
            "Some **bold** text",
            " continues\n",
            "\n- one\n",
            "- two\n",
            "\n1. first\n",
            "\n```swift\n",
            "let x = 1\n",
            "```\n",
            "> quoted\n",
            "\n---\n",
            "Done",
        ]
        for chunk in chunks {
            md.append(chunk)
            XCTAssertEqual(md.blocks, IncrementalMarkdown.parse(md.source), "chunk \(chunk.debugDescription)")
        }
    }

    func testAppendOnlyReparsesTheLastBlock() {
        var md = IncrementalMarkdown()
        let paragraphs = (1...300).map { "paragraph \($0) with enough words to be a real block" }
            .joined(separator: "\n\n")
        md.append(paragraphs)
        XCTAssertEqual(md.blocks.count, 300)

        let before = md.reparsedCharacterCount
        md.append(" more")
        let cost = md.reparsedCharacterCount - before
        XCTAssertLessThan(cost, 100, "one token must re-parse the last block, not the 300-block transcript")
    }

    func testCodeFenceKeepsLaterOffsetsCorrect() {
        var md = IncrementalMarkdown()
        md.append("```\ncode\n```\n\nAfter the fence")
        XCTAssertEqual(md.blocks, [
            .code(language: nil, body: "code", closed: true),
            .paragraph("After the fence"),
        ])
        md.append(" grows")
        XCTAssertEqual(md.blocks.last, .paragraph("After the fence grows"))
        XCTAssertEqual(md.blocks, IncrementalMarkdown.parse(md.source))
    }

    // MARK: Tables

    func testTableBecomesOneBlockAndTheProseAfterItStaysProse() {
        let blocks = IncrementalMarkdown.parse("""
        | File | Status |
        | --- | --- |
        | a.md | new |
        After the table.
        """)

        guard blocks.count == 2, case .table(let table) = blocks[0] else {
            return XCTFail("expected a table block followed by a paragraph, got \(blocks)")
        }
        XCTAssertEqual(table.header, ["File", "Status"])
        XCTAssertEqual(table.rows, [["a.md", "new"]])
        XCTAssertEqual(blocks[1], .paragraph("After the table."))
    }

    func testTableOnlyFormsWhenTheDelimiterRowArrives() {
        var md = IncrementalMarkdown()
        md.append("| a | b |\n")
        XCTAssertEqual(md.blocks, [.paragraph("| a | b |")],
                       "a header alone is still just a sentence with pipes")

        md.append("| --- | --- |\n")
        guard md.blocks.count == 1, case .table(let table) = md.blocks[0] else {
            return XCTFail("expected the delimiter row to turn the line into a table, got \(md.blocks)")
        }
        XCTAssertEqual(table.header, ["a", "b"])
        XCTAssertEqual(table.rows, [])
    }

    func testStreamedTableMatchesAFullParse() {
        let document = """
        Before the table:

        | Name | Note |
        | :--- | ---: |
        | `a | b` | left \\| right |
        | short |

        After the table.
        """
        var md = IncrementalMarkdown()
        var index = document.startIndex
        while index < document.endIndex {
            let end = document.index(index, offsetBy: 3, limitedBy: document.endIndex) ?? document.endIndex
            md.append(String(document[index..<end]))
            XCTAssertEqual(md.blocks, IncrementalMarkdown.parse(md.source),
                           "split at \(document.distance(from: document.startIndex, to: end))")
            index = end
        }

        XCTAssertEqual(md.blocks.count, 3)
        guard case .table(let table) = md.blocks[1] else { return XCTFail() }
        XCTAssertEqual(table.alignments, [.leading, .trailing])
        XCTAssertEqual(table.rows, [["`a | b`", "left | right"], ["short", ""]])
    }

    func testStreamedTableWithoutOuterPipesMatchesAFullParse() {
        let document = """
        Status | Meaning
        --- | ---
        ok | fine
        fail | broken
        """
        var md = IncrementalMarkdown()
        // One character at a time: every partial row ("o", "ok", "ok |") must parse
        // the same as a full re-parse of what has arrived.
        for character in document {
            md.append(String(character))
            XCTAssertEqual(md.blocks, IncrementalMarkdown.parse(md.source),
                           "after \(md.source.debugDescription)")
        }
        guard md.blocks.count == 1, case .table(let table) = md.blocks[0] else {
            return XCTFail("expected one table block, got \(md.blocks)")
        }
        XCTAssertEqual(table.rows, [["ok", "fine"], ["fail", "broken"]])
    }

    func testTableFollowedByMoreBlocksKeepsOffsetsCorrect() {
        var md = IncrementalMarkdown()
        md.append("| a | b |\n| --- | --- |\n| 1 | 2 |\n\nAfter the table.")
        XCTAssertEqual(md.blocks.count, 2)
        md.append(" grows")
        XCTAssertEqual(md.blocks.last, .paragraph("After the table. grows"))
        XCTAssertEqual(md.blocks, IncrementalMarkdown.parse(md.source))
    }

    func testChunkedAppendsMatchAFullParseForArbitrarySplits() {
        let document = """
        # Deploy notes

        The **build** is green, see `ci.yml`.

        - first item
        - second item

        1. step one
        2. step two

        ```swift
        let x = 1
        // a comment

        let y = 2
        ```

        > quoted line

        | Step | State |
        | --- | --- |
        | build | green |
        | test | red |

        ---
        trailing paragraph
        """
        var seed: UInt64 = 0x9E37_79B9_7F4A_7C15
        func next() -> Int {
            seed = seed &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
            return Int(seed >> 33)
        }

        var md = IncrementalMarkdown()
        var index = document.startIndex
        while index < document.endIndex {
            let remaining = document.distance(from: index, to: document.endIndex)
            let take = min(remaining, 1 + next() % 7)
            let end = document.index(index, offsetBy: take)
            md.append(String(document[index..<end]))
            XCTAssertEqual(md.blocks, IncrementalMarkdown.parse(md.source), "split at \(document.distance(from: document.startIndex, to: end))")
            index = end
        }
        XCTAssertEqual(md.blocks.count, 11)
    }
}
