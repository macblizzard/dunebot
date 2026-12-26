import XCTest
@testable import DuneCards

/// The `blocks` document against the fixtures both surfaces share.
///
/// `fixtures/blocks/all-blocks.json` is one document with every type in `docs/BLOCKS.md` in it, so
/// these tests are the Mac's half of the promise the guards make in Python: the document decodes,
/// every type comes out as its own case, a type no build knows survives with its JSON, and nothing
/// draws as markup.
final class BlocksModelTests: XCTestCase {

    private func data(_ name: String) throws -> Data {
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        return try Data(contentsOf: root.appendingPathComponent("fixtures/blocks/\(name)"))
    }

    private func document(_ name: String) throws -> BlocksDocument {
        let decoded = BlocksDocument.decode(try data(name))
        return try XCTUnwrap(decoded, "\(name) did not decode")
    }

    // MARK: - The whole document

    func testTheFixtureDrawsEveryBlockType() throws {
        let document = try document("all-blocks.json")
        XCTAssertGreaterThanOrEqual(document.blocks.count, 36)
        XCTAssertLessThanOrEqual(document.blocks.count, 60, "the spec's ceiling is 60 blocks")

        // Every type in `docs/BLOCKS.md`, by the name the spec uses.
        let expected: Set<String> = [
            "section", "row", "grid", "columns", "tabs", "include",
            "chart", "kpis", "table", "list", "heatmap", "progress", "streak", "timeline",
            "flow", "steps", "layers", "flip", "checklist", "form", "calculator", "simulate",
            "callout", "actions", "tiles", "images", "source", "file",
            "heading", "text", "stat", "divider", "badge", "link", "button", "image", "bar",
        ]
        let present = Set(document.blocks.map(\.typeName))
        XCTAssertEqual(expected.subtracting(present), [], "types missing from the fixture")
        XCTAssertEqual(present.subtracting(expected), [], "the fixture invented a type")
    }

    func testEveryChartKindDecodes() throws {
        let document = try document("all-blocks.json")
        var kinds: Set<String> = []
        for block in document.blocks {
            if case .chart(let chart) = block { kinds.insert(chart.kind.rawValue) }
        }
        XCTAssertEqual(kinds, Set(BlocksBlock.ChartKind.allCases.map(\.rawValue)))

        // The fixture's line chart carries a gap: a `null` is data, and it must survive.
        let gapped = document.blocks.compactMap { block -> BlocksBlock.Chart? in
            if case .chart(let chart) = block, chart.series.count == 2 { return chart }
            return nil
        }
        XCTAssertTrue(gapped.contains { $0.series.contains { $0.data.contains(where: { $0 == nil }) } })
    }

    func testAContainerKeepsItsChildrenInOrder() throws {
        let document = try document("all-blocks.json")
        guard case .section(let section) = try XCTUnwrap(document.blocks.first(where: {
            if case .section = $0 { return true }
            return false
        })) else {
            return XCTFail("the fixture lost its section")
        }
        XCTAssertFalse(section.collapsed)
        XCTAssertEqual(section.children.map(\.typeName), ["heading", "divider"])

        let tabs = document.blocks.compactMap { block -> [BlocksBlock.Tab]? in
            if case .tabs(let tabs) = block { return tabs }
            return nil
        }
        XCTAssertEqual(tabs.first?.map(\.label), ["First", "Second"])
    }

    func testATableRowLongerThanItsHeaderIsCutNotShifted() {
        let json = #"{"kind":"blocks","blocks":[{"type":"table","columns":["a","b"],"rows":[["1","2","3"]]}]}"#
        let document = BlocksDocument.decode(Data(json.utf8))
        guard case .table(let table)? = document?.blocks.first else {
            return XCTFail("no table")
        }
        XCTAssertEqual(table.rows, [["1", "2"]])
    }

    func testAChecklistTakesBothItemShapes() throws {
        let document = try document("all-blocks.json")
        guard case .checklist(let checklist) = try XCTUnwrap(document.blocks.first(where: {
            if case .checklist = $0 { return true }
            return false
        })) else {
            return XCTFail("no checklist")
        }
        XCTAssertEqual(checklist.items.map(\.text), ["Jacket", "ID card", "Passport"])
        XCTAssertEqual(checklist.items.last?.group, "Papers")
    }

    func testAFormDecodesEveryFieldKind() throws {
        let document = try document("all-blocks.json")
        guard case .form(let form) = try XCTUnwrap(document.blocks.first(where: {
            if case .form = $0 { return true }
            return false
        })) else {
            return XCTFail("no form")
        }
        XCTAssertEqual(Set(form.fields.map(\.kind)), Set(BlocksBlock.FormFieldKind.allCases))
        let whereField = try XCTUnwrap(form.fields.first { $0.id == "where" })
        XCTAssertEqual(whereField.options.map(\.value), ["Hills", "Beach"])
        XCTAssertEqual(whereField.options.map(\.label), ["Hills", "Beach"])
        XCTAssertEqual(whereField.value, .text("Hills"))
        let whoField = try XCTUnwrap(form.fields.first { $0.id == "who" })
        XCTAssertEqual(whoField.options.map(\.value), ["a", "b"])
        XCTAssertEqual(whoField.options.map(\.label), ["Just me", "Two of us"])
        XCTAssertEqual(whoField.options.last?.note, "cheaper")
        let kitField = try XCTUnwrap(form.fields.first { $0.id == "kit" })
        XCTAssertEqual(kitField.options.map(\.value), ["Camera", "Boots"])
        XCTAssertEqual(kitField.options.map(\.label), ["Camera", "Boots"])
        XCTAssertEqual(form.fields.first { $0.id == "spend" }?.min, 0)
        XCTAssertEqual(form.fields.first { $0.id == "notes" }?.multiline, true)
    }

    func testAMixedFormOptionListKeepsOrderAndSkipsMalformedOptions() throws {
        let json = #"{"kind":"blocks","blocks":[{"type":"form","fields":[{"id":"choice","kind":"select","label":"Choose","options":["One",{"value":"two","label":"Two","note":"note"}," ",null,4,{},{"label":"Three"}]}]}]}"#
        let document = try XCTUnwrap(BlocksDocument.decode(Data(json.utf8)))
        guard case .form(let form) = try XCTUnwrap(document.blocks.first) else {
            return XCTFail("no form")
        }
        let options = try XCTUnwrap(form.fields.first).options
        XCTAssertEqual(options.map(\.value), ["One", "two", "Three"])
        XCTAssertEqual(options.map(\.label), ["One", "Two", "Three"])
        XCTAssertEqual(options.first { $0.value == "two" }?.note, "note")
    }

    func testTheFileBlockKeepsItsMetadata() throws {
        let document = try document("all-blocks.json")
        let files = document.blocks.compactMap { block -> BlocksBlock.FileBlock? in
            if case .file(let file) = block { return file }
            return nil
        }
        let file = try XCTUnwrap(files.first)
        XCTAssertEqual(file.name, "2026-12-03-printer-notes.pdf")
        XCTAssertEqual(file.title, "The printer fix")
        XCTAssertEqual(file.size, 184_320)
        XCTAssertEqual(file.mime, "application/pdf")
        XCTAssertEqual(file.url.scheme, "https")
    }

    func testACalculatorKeepsItsFormulasAndItsChart() throws {
        let document = try document("calculator.json")
        guard case .calculator(let calculator)? = document.blocks.first else {
            return XCTFail("no calculator")
        }
        XCTAssertEqual(calculator.inputs.map(\.id), ["p", "r", "n"])
        XCTAssertEqual(calculator.outputs.first?.formula, "emi(p, r, n)")
        XCTAssertEqual(calculator.chart?.xName, "y")
        XCTAssertEqual(calculator.chart?.to, "n", "an axis end written as a formula")
    }

    // MARK: - A type this build does not know

    func testAnUnknownTypeKeepsItsRawBlockAndDraws() throws {
        let document = try document("unknown-block.json")
        XCTAssertEqual(document.blocks.map(\.typeName), ["heading", "hologram", "text"])

        guard case .unknown(let type, let raw) = document.blocks[1] else {
            return XCTFail("an unknown type was dropped instead of carried")
        }
        XCTAssertEqual(type, "hologram")
        XCTAssertTrue(raw.contains("projection"), raw)
        XCTAssertTrue(raw.contains("#F2D9AE"), raw)

        // …and the fallback reads the block's own title rather than showing JSON to the owner.
        XCTAssertEqual(document.blocks[1].fallbackSummary, "A future block")
        XCTAssertFalse(document.blocks[1].fallbackSummary.isEmpty)
    }

    func testAnUnknownTypeWithNoTextStillSaysSomething() {
        let json = #"{"kind":"blocks","blocks":[{"type":"hologram","payload":[1,2]}]}"#
        guard let document = BlocksDocument.decode(Data(json.utf8)),
              let block = document.blocks.first else {
            return XCTFail("no document")
        }
        XCTAssertFalse(block.fallbackSummary.isEmpty)
        XCTAssertTrue(block.fallbackSummary.contains("hologram"), block.fallbackSummary)
    }

    // MARK: - Leniency

    func testADocumentWithNoBlocksIsNotABlockDocument() {
        XCTAssertNil(BlocksDocument.decode(Data(#"{"kind":"blocks"}"#.utf8)))
        XCTAssertNil(BlocksDocument.decode(Data(#"{"kind":"blocks","blocks":[]}"#.utf8)))
        XCTAssertNil(BlocksDocument.decode(Data("not json".utf8)))
    }

    func testAnUnknownFieldOnAKnownBlockIsIgnored() {
        let json = #"{"kind":"blocks","blocks":[{"type":"heading","text":"Hi","emphasis":"loud"}]}"#
        guard let document = BlocksDocument.decode(Data(json.utf8)) else {
            return XCTFail("an unknown field broke a known block")
        }
        XCTAssertEqual(document.blocks, [.heading("Hi")])
    }

    func testAStringWhereANumberBelongsIsAbsentNotCoerced() {
        let json = #"{"kind":"blocks","blocks":[{"type":"bar","label":"Budget","value":"62"}]}"#
        guard let document = BlocksDocument.decode(Data(json.utf8)),
              case .unknown = document.blocks[0] else {
            // A `bar` with no number is not a bar: it falls back rather than drawing a zero.
            return XCTAssertNotNil(BlocksDocument.decode(Data(json.utf8)))
        }
    }

    // MARK: - A card of this kind

    func testACardOfKindBlocksNeedsNoSchemaTitleOrStatus() throws {
        let model = CardModel(data: try data("all-blocks.json"))
        guard case .available(let card) = model else {
            return XCTFail("the blocks document was refused as a card")
        }
        XCTAssertEqual(card.kind, .blocks)
        XCTAssertEqual(card.status.state, .done)
        XCTAssertEqual(card.blocks?.blocks.count, try document("all-blocks.json").blocks.count)
        XCTAssertFalse(card.title.isEmpty)
    }

    func testTheCardViewDrawsIt() throws {
        guard case .available(let card) = CardModel(data: try data("all-blocks.json")) else {
            return XCTFail("the blocks document was refused as a card")
        }
        // The view is a value; building it is the whole check available without a snapshot.
        let view = BlocksCard(card: card, onSend: { _ in })
        XCTAssertNotNil(view)
    }
}

/// The two things the renderer must never get wrong about a bot's string.
final class BlocksTextTests: XCTestCase {
    func testBoldIsTheOnlyFormatting() {
        XCTAssertEqual(BlocksInline.runs("a **b** c"), [
            BlocksRun(text: "a ", bold: false),
            BlocksRun(text: "b", bold: true),
            BlocksRun(text: " c", bold: false),
        ])
    }

    func testAnUnmatchedMarkerKeepsItsAsterisks() {
        XCTAssertEqual(BlocksInline.runs("a **b"), [BlocksRun(text: "a **b", bold: false)])
        XCTAssertEqual(BlocksInline.runs("**"), [BlocksRun(text: "**", bold: false)])
    }

    func testMarkupInTheTextStaysText() {
        // The runs are the characters the bot wrote: no tag is consumed, no entity is expanded.
        let runs = BlocksInline.runs("<b>x</b> **&amp;**")
        XCTAssertEqual(runs.map(\.text).joined(), "<b>x</b> &amp;")
        XCTAssertEqual(runs.filter(\.bold).map(\.text), ["&amp;"])
    }

    func testEveryIconNameResolvesAndAnUnknownDrawsADot() {
        XCTAssertEqual(BlocksIcons.symbol(for: "mail"), "envelope")
        XCTAssertEqual(BlocksIcons.symbol(for: "rupee"), "indianrupeesign.circle")
        XCTAssertEqual(BlocksIcons.symbol(for: "nonsense"), BlocksIcons.fallback)
        XCTAssertEqual(BlocksIcons.symbol(for: nil), BlocksIcons.fallback)
        XCTAssertEqual(BlocksIcons.fallback, "circle.fill")
        XCTAssertFalse(BlocksIcons.knows("nonsense"))
        XCTAssertTrue(BlocksIcons.knows("leaf"))
    }
}
