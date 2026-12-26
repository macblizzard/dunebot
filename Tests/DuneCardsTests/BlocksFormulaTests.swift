import XCTest
@testable import DuneCards

/// The formula grammar against the corpus both surfaces share.
///
/// The corpus is the contract: the same file is read by the web surface's tests, so a change to a
/// definition here that is not a change there is a red test on one side or the other.
final class BlocksFormulaTests: XCTestCase {

    private struct Corpus: Decodable {
        struct Case: Decodable {
            let expr: String
            let expect: Double?
            let tolerance: Double?
            let error: String?
        }

        let values: [String: Double]
        let cases: [Case]
    }

    private func corpus() throws -> Corpus {
        // `Tests/DuneCardsTests/<this file>` → three levels up is the repository root.
        let root = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let url = root.appendingPathComponent("fixtures/blocks/formulas.json")
        let data = try Data(contentsOf: url)
        return try JSONDecoder().decode(Corpus.self, from: data)
    }

    func testEveryCaseInTheSharedCorpusComesOut() throws {
        let corpus = try corpus()
        XCTAssertGreaterThanOrEqual(corpus.cases.count, 40)

        for entry in corpus.cases {
            guard let expect = entry.expect else { continue }
            let result = BlocksFormula.evaluate(entry.expr, values: corpus.values)
            switch result {
            case .success(let value):
                XCTAssertEqual(value, expect, accuracy: entry.tolerance ?? 1e-6, entry.expr)
            case .failure(let failure):
                XCTFail("\(entry.expr) was refused: \(failure.sentence)")
            }
        }
    }

    func testEveryRefusalInTheSharedCorpusIsRefusedForThatReason() throws {
        let corpus = try corpus()
        var checked = 0
        for entry in corpus.cases {
            guard let word = entry.error else { continue }
            checked += 1
            switch BlocksFormula.evaluate(entry.expr, values: corpus.values) {
            case .success(let value):
                XCTFail("\(entry.expr) evaluated to \(value) instead of being refused")
            case .failure(let failure):
                XCTAssertTrue(failure.reason.contains(word),
                              "\(entry.expr): `\(failure.reason)` does not mention `\(word)`")
                XCTAssertFalse(failure.sentence.isEmpty, "the card must explain the refusal")
            }
        }
        XCTAssertGreaterThanOrEqual(checked, 4)
    }

    func testAnUnknownFunctionIsRefusedByName() {
        guard case .failure(let failure) = BlocksFormula.evaluate("npv(1000, 0.1)") else {
            return XCTFail("`npv` was evaluated")
        }
        XCTAssertTrue(failure.sentence.contains("npv"), failure.sentence)
    }

    func testDivisionByZeroIsRefused() {
        guard case .failure(let failure) = BlocksFormula.evaluate("1 / 0") else {
            return XCTFail("a division by zero produced a number")
        }
        XCTAssertTrue(failure.sentence.contains("zero"), failure.sentence)
    }

    func testAMissingValueIsNamed() {
        guard case .failure(let failure) = BlocksFormula.evaluate("p + 1") else {
            return XCTFail("an unbound name produced a number")
        }
        XCTAssertTrue(failure.sentence.contains("p"), failure.sentence)
    }

    func testThePrecedenceIsTheGrammars() {
        XCTAssertEqual(BlocksFormula.value("2 + 3 * 4"), 14)
        XCTAssertEqual(BlocksFormula.value("2 ^ 3 ^ 2"), 512)
        XCTAssertEqual(BlocksFormula.value("3 - 2 - 1"), 0)
        XCTAssertEqual(BlocksFormula.value("-(-4)"), 4)
        XCTAssertEqual(BlocksFormula.value("if(1 < 2, 10, 20)"), 10)
        XCTAssertEqual(BlocksFormula.value("round(2.5)"), 3)
        XCTAssertEqual(BlocksFormula.value("round(-2.5)"), -3)
    }

    /// The EMI of a known loan: ₹40 lakh at 8.5% over 20 years is ₹34,713 a month, which is what a
    /// bank's own calculator says.
    func testTheEmiIsTheMonthlyPayment() {
        XCTAssertEqual(BlocksFormula.emi(4_000_000, 8.5, 20), 34_712.93, accuracy: 0.01)
        XCTAssertEqual(BlocksFormula.emi(100_000, 10, 1), 8_791.59, accuracy: 0.01)
        XCTAssertEqual(BlocksFormula.emi(0, 8, 20), 0)
    }

    func testTheSipIsPaidAtTheStartOfTheMonth() {
        XCTAssertEqual(BlocksFormula.sipValue(10_000, 12, 10), 2_323_390.76, accuracy: 0.01)
        XCTAssertEqual(BlocksFormula.sipValue(10_000, 0, 2), 240_000, accuracy: 0.01)
    }

    func testTheBalanceFallsToZeroAtTheEndAndTheHalvesAddUp() {
        XCTAssertEqual(BlocksFormula.balance(4_000_000, 8.5, 20, 20), 0, accuracy: 0.01)

        let owed = BlocksFormula.balance(4_000_000, 8.5, 20, 5)
        let paid = BlocksFormula.emi(4_000_000, 8.5, 20) * 60
        let interest = BlocksFormula.interestPaid(4_000_000, 8.5, 20, 5)
        let principal = paid - interest
        XCTAssertEqual(owed, 3_525_087.32, accuracy: 0.01)
        XCTAssertEqual(principal, 474_912.68, accuracy: 0.01)
        XCTAssertEqual(principal, 4_000_000 - owed, accuracy: 0.01)
        XCTAssertEqual(interest, 1_607_863.08, accuracy: 0.01)
    }

    func testAPrepaymentShortensTheLoan() {
        XCTAssertEqual(BlocksFormula.prepayYears(4_000_000, 8.5, 20, 100_000), 7, accuracy: 0.01)
        XCTAssertGreaterThan(BlocksFormula.prepayInterest(4_000_000, 8.5, 20, 100_000), 0)
        // No extra, no saving: the guard that keeps a `0` input from looking like a result.
        XCTAssertEqual(BlocksFormula.prepayYears(4_000_000, 8.5, 20, 0), 0)
        XCTAssertEqual(BlocksFormula.prepayInterest(4_000_000, 8.5, 20, 0), 0)
    }
}
