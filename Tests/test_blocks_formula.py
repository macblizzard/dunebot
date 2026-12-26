"""The formula grammar `calculator` and `simulate` share, checked against the shared corpus.

`docs/BLOCKS.md` defines a closed grammar and eight financial helpers; each *surface* evaluates it,
so the same expression must produce the same number on the Mac, the phone and the web page. No Swift
builds on this box, so the check is done twice over:

* **the corpus is true.** `fixtures/blocks/formulas.json` is evaluated here by a second, independent
  reading of the grammar — written from the document, not transcribed from the Swift — and every
  `expect` must come out. A wrong number in the corpus would otherwise be certified by both
  surfaces agreeing with it.
* **the Swift implements that grammar and nothing else.** The function names, the operators, the
  refusals (an unknown call is refused *by name*, a division by zero is refused rather than drawn)
  and the financial definitions are read out of `Sources/DuneCards/BlocksFormula.swift`, and the
  corpus is the file its own Swift test reads.
"""

from __future__ import annotations

import json
import math
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SPEC = (ROOT / "docs" / "BLOCKS.md").read_text(encoding="utf-8")
FORMULA = (ROOT / "Sources" / "DuneCards" / "BlocksFormula.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneCards" / "BlocksModel.swift").read_text(encoding="utf-8")
SWIFT_TESTS = (ROOT / "Tests" / "DuneCardsTests" / "BlocksFormulaTests.swift").read_text(encoding="utf-8")

CORPUS_PATH = ROOT / "fixtures" / "blocks" / "formulas.json"
CORPUS = json.loads(CORPUS_PATH.read_text(encoding="utf-8"))

#: The spec's list of calls, read from the paragraph that names them. `min` and `max` are written
#: without arguments in that sentence, so the name is taken whether or not a bracket follows it.
_GRAMMAR_PARAGRAPH = SPEC.split("evaluated by the surface from a closed grammar", 1)[1].split("No other calls exist", 1)[0]
SPEC_FUNCTIONS = sorted(set(re.findall(r"`([a-z_]+)[(`]", _GRAMMAR_PARAGRAPH)))

#: The operators the spec gives the grammar.
SPEC_OPERATORS = ("+", "-", "*", "/", "^", "<", ">", "==")


# ---------------------------------------------------------------------------
# A second reading of the grammar
# ---------------------------------------------------------------------------

class FormulaError(Exception):
    pass


def _round_half_away(value: float) -> float:
    """`Double.rounded()` in Swift: nearest, ties away from zero. Python's `round` is banker's."""
    return math.floor(value + 0.5) if value >= 0 else math.ceil(value - 0.5)


def tokenize(text: str):
    tokens = []
    index = 0
    while index < len(text):
        char = text[index]
        if char in " \t\n\r":
            index += 1
        elif char.isdigit() or char == ".":
            start = index
            seen_dot = False
            seen_exponent = False
            while index < len(text):
                if text[index].isdigit():
                    index += 1
                elif text[index] == "." and not seen_dot and not seen_exponent:
                    seen_dot = True
                    index += 1
                elif text[index] in "eE" and not seen_exponent and index > start:
                    seen_exponent = True
                    index += 1
                    if index < len(text) and text[index] in "+-":
                        index += 1
                else:
                    break
            tokens.append(("number", float(text[start:index])))
        elif char.isalpha() or char == "_":
            start = index
            while index < len(text) and (text[index].isalnum() or text[index] == "_"):
                index += 1
            tokens.append(("name", text[start:index]))
        elif char == "=":
            if index + 1 < len(text) and text[index + 1] == "=":
                tokens.append(("symbol", "=="))
                index += 2
            else:
                raise FormulaError("single =")
        elif char in "+-*/^()<>,.":
            tokens.append(("symbol", char))
            index += 1
        else:
            raise FormulaError("bad character %r" % char)
    return tokens


class Parser:
    def __init__(self, tokens):
        self.tokens = tokens
        self.index = 0

    def peek(self):
        return self.tokens[self.index] if self.index < len(self.tokens) else None

    def take(self, symbol):
        token = self.peek()
        if token and token[0] == "symbol" and token[1] == symbol:
            self.index += 1
            return True
        return False

    def parse(self):
        if not self.tokens:
            raise FormulaError("empty")
        node = self.comparison()
        if self.index != len(self.tokens):
            raise FormulaError("trailing tokens")
        return node

    def comparison(self):
        node = self.additive()
        while True:
            token = self.peek()
            if token and token[0] == "symbol" and token[1] in ("<", ">", "=="):
                self.index += 1
                node = ("binary", token[1], node, self.additive())
            else:
                return node

    def additive(self):
        node = self.multiplicative()
        while True:
            token = self.peek()
            if token and token[0] == "symbol" and token[1] in ("+", "-"):
                self.index += 1
                node = ("binary", token[1], node, self.multiplicative())
            else:
                return node

    def multiplicative(self):
        node = self.power()
        while True:
            token = self.peek()
            if token and token[0] == "symbol" and token[1] in ("*", "/"):
                self.index += 1
                node = ("binary", token[1], node, self.power())
            else:
                return node

    def power(self):
        base = self.unary()
        if self.take("^"):
            return ("binary", "^", base, self.power())  # right-associative
        return base

    def unary(self):
        if self.take("-"):
            return ("negate", self.unary())
        if self.take("+"):
            return self.unary()
        return self.primary()

    def primary(self):
        token = self.peek()
        if token is None:
            raise FormulaError("short")
        kind, value = token
        if kind == "number":
            self.index += 1
            return ("number", value)
        if kind == "name":
            self.index += 1
            if self.take("("):
                arguments = []
                if not self.take(")"):
                    while True:
                        arguments.append(self.comparison())
                        if self.take(","):
                            continue
                        if self.take(")"):
                            break
                        raise FormulaError("unclosed call")
                return ("call", value, arguments)
            return ("name", value)
        if kind == "symbol" and value == "(":
            self.index += 1
            node = self.comparison()
            if not self.take(")"):
                raise FormulaError("unclosed paren")
            return node
        raise FormulaError("bad start %r" % (value,))


def _emi(principal, annual_rate, years):
    months = round(years * 12)
    if months <= 0 or principal <= 0:
        return 0.0
    rate = annual_rate / 100 / 12
    if rate == 0:
        return principal / months
    growth = (1 + rate) ** months
    if growth <= 1:
        return principal / months
    return principal * rate * growth / (growth - 1)


def _sip_value(monthly, annual_rate, years):
    months = round(years * 12)
    if months <= 0:
        return 0.0
    rate = annual_rate / 100 / 12
    if rate == 0:
        return monthly * months
    growth = (1 + rate) ** months
    return monthly * (growth - 1) / rate * (1 + rate)


def _balance(principal, annual_rate, years, after):
    months = round(years * 12)
    paid = max(0, min(months, round(after * 12)))
    if months <= 0 or principal <= 0:
        return 0.0
    payment = _emi(principal, annual_rate, years)
    rate = annual_rate / 100 / 12
    if rate == 0:
        return max(0.0, principal - payment * paid)
    growth = (1 + rate) ** paid
    return max(0.0, principal * growth - payment * (growth - 1) / rate)


def _interest_paid(principal, annual_rate, years, after):
    months = round(years * 12)
    paid = max(0, min(months, round(after * 12)))
    if months <= 0 or principal <= 0:
        return 0.0
    payment = _emi(principal, annual_rate, years)
    return max(0.0, payment * paid - (principal - _balance(principal, annual_rate, years, after)))


def _payoff(principal, annual_rate, years, yearly_extra):
    months = round(years * 12)
    if months <= 0 or principal <= 0:
        return (0.0, 0.0)
    payment = _emi(principal, annual_rate, years)
    rate = annual_rate / 100 / 12
    owed, interest, month = principal, 0.0, 0.0
    while owed > 0.005 and month < 1200:
        month += 1
        charged = owed * rate
        part = payment - charged
        if month % 12 == 0:
            part += yearly_extra
        if part <= 0:
            break
        part = min(part, owed)
        owed -= part
        interest += charged
    return (month, interest)


def _prepay_years(principal, annual_rate, years, yearly_extra):
    if yearly_extra <= 0:
        return 0.0
    with_extra = _payoff(principal, annual_rate, years, yearly_extra)[0]
    return max(0.0, (round(years * 12) - with_extra) / 12)


def _prepay_interest(principal, annual_rate, years, yearly_extra):
    if yearly_extra <= 0:
        return 0.0
    return max(0.0, _payoff(principal, annual_rate, years, 0)[1]
               - _payoff(principal, annual_rate, years, yearly_extra)[1])


def _arity(name, count):
    raise FormulaError("%s: wrong number of values (%d)" % (name, count))


def _call(name, args):
    if name == "min":
        return min(args) if args else _arity(name, 0)
    if name == "max":
        return max(args) if args else _arity(name, 0)
    if name == "abs":
        return abs(args[0]) if len(args) == 1 else _arity(name, len(args))
    if name == "round":
        if len(args) == 1:
            return _round_half_away(args[0])
        if len(args) == 2:
            scale = 10 ** args[1]
            return _round_half_away(args[0] * scale) / scale
        return _arity(name, len(args))
    if name == "if":
        return (args[1] if args[0] != 0 else args[2]) if len(args) == 3 else _arity(name, len(args))
    if name == "emi":
        return _emi(*args) if len(args) == 3 else _arity(name, len(args))
    if name in ("sip", "sip_value"):
        return _sip_value(*args) if len(args) == 3 else _arity(name, len(args))
    if name == "pct":
        return (0.0 if args[1] == 0 else args[0] / args[1] * 100) if len(args) == 2 else _arity(name, len(args))
    if name == "balance":
        return _balance(*args) if len(args) == 4 else _arity(name, len(args))
    if name == "principal_paid":
        return max(0.0, args[0] - _balance(*args)) if len(args) == 4 else _arity(name, len(args))
    if name == "interest_paid":
        return _interest_paid(*args) if len(args) == 4 else _arity(name, len(args))
    if name == "prepay_years":
        return _prepay_years(*args) if len(args) == 4 else _arity(name, len(args))
    if name == "prepay_interest":
        return _prepay_interest(*args) if len(args) == 4 else _arity(name, len(args))
    raise FormulaError("unknown function: %s" % name)


def _evaluate(node, values):
    kind = node[0]
    if kind == "number":
        return float(node[1])
    if kind == "name":
        if node[1] not in values:
            raise FormulaError("no value for %s" % node[1])
        return float(values[node[1]])
    if kind == "negate":
        return -_evaluate(node[1], values)
    if kind == "binary":
        symbol, left, right = node[1], node[2], node[3]
        a = _evaluate(left, values)
        if symbol == "+":
            return a + _evaluate(right, values)
        if symbol == "-":
            return a - _evaluate(right, values)
        if symbol == "*":
            return a * _evaluate(right, values)
        if symbol == "/":
            b = _evaluate(right, values)
            if b == 0:
                raise FormulaError("division by zero")
            return a / b
        if symbol == "^":
            return a ** _evaluate(right, values)
        b = _evaluate(right, values)
        if symbol == "<":
            return 1.0 if a < b else 0.0
        if symbol == ">":
            return 1.0 if a > b else 0.0
        if symbol == "==":
            return 1.0 if a == b else 0.0
        raise FormulaError("bad operator")
    if kind == "call":
        return _call(node[1], [_evaluate(argument, values) for argument in node[2]])
    raise FormulaError("bad node")


def value_of(expression: str, values=None) -> float:
    return _evaluate(Parser(tokenize(expression)).parse(), values or {})


# ---------------------------------------------------------------------------
# The corpus
# ---------------------------------------------------------------------------

class TheCorpusIsTrue(unittest.TestCase):
    def setUp(self) -> None:
        self.values = CORPUS["values"]
        self.cases = CORPUS["cases"]

    def test_the_corpus_is_the_document_it_claims_to_be(self) -> None:
        self.assertEqual(CORPUS["kind"], "blocks-formulas.v1")
        self.assertGreaterEqual(len(self.cases), 40, "the corpus shrank")
        self.assertTrue(self.values, "a case with no scope to evaluate in")

    def test_every_expected_number_is_what_the_grammar_gives(self) -> None:
        for case in self.cases:
            if "error" in case:
                continue
            with self.subTest(expr=case["expr"]):
                got = value_of(case["expr"], self.values)
                self.assertAlmostEqual(got, case["expect"],
                                       delta=case.get("tolerance", 1e-6),
                                       msg=f"{case['expr']} → {got}, corpus says {case['expect']}")

    def test_every_refusal_is_refused_and_says_why(self) -> None:
        refusals = [case for case in self.cases if "error" in case]
        self.assertGreaterEqual(len(refusals), 4, "the corpus stopped checking refusals")
        for case in refusals:
            with self.subTest(expr=case["expr"]):
                with self.assertRaises(FormulaError) as raised:
                    value_of(case["expr"], self.values)
                self.assertIn(case["error"].split(":")[0], str(raised.exception))

    def test_the_corpus_exercises_every_function_in_the_spec(self) -> None:
        called = {name for case in self.cases
                  for name in re.findall(r"([a-z_]+)\s*\(", case["expr"])}
        self.assertEqual(sorted(set(SPEC_FUNCTIONS) - called), [],
                         "these calls have no case in the corpus")

    def test_rounding_is_half_away_from_zero(self) -> None:
        # The one place two languages disagree by default: Python rounds 2.5 to 2, Swift to 3.
        cases = {case["expr"]: case["expect"] for case in self.cases if "expect" in case}
        self.assertEqual(cases.get("round(2.5)"), 3)
        self.assertEqual(cases.get("round(-2.5)"), -3)
        self.assertEqual(value_of("round(2.5)"), 3)


# ---------------------------------------------------------------------------
# The Swift reading
# ---------------------------------------------------------------------------

class TheSwiftReadsTheSameGrammar(unittest.TestCase):
    def test_the_function_list_is_the_specs(self) -> None:
        swift = FORMULA.split("public static let functions", 1)[1].split("= [", 1)[1].split("]", 1)[0]
        names = set(re.findall(r'"([a-z_]+)"', swift))
        self.assertEqual(sorted(names), sorted(SPEC_FUNCTIONS))

    def test_no_call_outside_the_list_can_be_evaluated(self) -> None:
        # Every arm of the evaluator's switch, against the declared list: a function that exists but
        # is not declared would be a hole in the grammar.
        call = FORMULA.split("func call(_ name: String", 1)[1].split("The financial helpers", 1)[0]
        arms = set(re.findall(r'case "([a-z_]+)"', call))
        declared = set(re.findall(r'"([a-z_]+)"',
                                  FORMULA.split("public static let functions", 1)[1].split("= [", 1)[1].split("]", 1)[0]))
        self.assertTrue(arms)
        self.assertEqual(sorted(arms - declared), [], "an arm the declared list does not name")
        self.assertEqual(sorted(declared - arms - {"sip_value"}), [], "a declared call with no arm")
        # …and anything else is refused by name, with the name in the sentence.
        self.assertIn("is not a function this grammar has", call)

    def test_the_operators_are_the_specs(self) -> None:
        self.assertIn('public static let operators: [String] = ["+", "-", "*", "/", "^", "(", ")", "<", ">", "=="]', FORMULA)
        for operator in SPEC_OPERATORS:
            self.assertIn(f'"{operator}"', FORMULA, operator)
        # `^` binds tighter than `*` and is right-associative: `power` calls itself, not `unary`.
        power = FORMULA.split("private mutating func power()", 1)[1].split("private mutating func unary", 1)[0]
        self.assertIn('let exponent = try power()', power)

    def test_a_division_by_zero_is_refused_not_drawn(self) -> None:
        self.assertIn('guard b != 0 else { throw Failure("this formula divides by zero", reason: "division by zero") }', FORMULA)

    def test_a_missing_value_is_named(self) -> None:
        self.assertIn("this formula uses `\\(name)`, which nothing gives a value", FORMULA)

    def test_the_financial_definitions_are_the_ones_the_corpus_pins(self) -> None:
        emi = FORMULA.split("public static func emi(", 1)[1].split("public static func sipValue", 1)[0]
        self.assertIn("let months = (years * 12).rounded()", emi)
        self.assertIn("let rate = annualRate / 100 / 12", emi)
        self.assertIn("pow(1 + rate, months)", emi)
        self.assertIn("principal * rate * growth / (growth - 1)", emi)

        sip = FORMULA.split("public static func sipValue(", 1)[1].split("public static func balance", 1)[0]
        self.assertIn("monthly * (growth - 1) / rate * (1 + rate)", sip)

        balance = FORMULA.split("public static func balance(", 1)[1].split("public static func interestPaid", 1)[0]
        self.assertIn("principal * growth - payment * (growth - 1) / rate", balance)
        self.assertIn("Swift.max(0,", balance)

        payoff = FORMULA.split("static func payoff(", 1)[1].split("public static func prepayYears", 1)[0]
        # The yearly extra is why this is a walk, and the walk has a cap: a view may not loop forever.
        self.assertIn("month.truncatingRemainder(dividingBy: 12) == 0", payoff)
        self.assertIn("month < 1200", payoff)
        self.assertIn("owed > 0.005", payoff)

    def test_the_corpus_is_the_file_the_swift_test_reads(self) -> None:
        self.assertIn("fixtures/blocks/formulas.json", SWIFT_TESTS)
        self.assertIn("fixtures", SWIFT_TESTS)
        self.assertIn("expect", SWIFT_TESTS)
        # The Swift test walks the same cases rather than carrying a second list.
        self.assertIn("cases", SWIFT_TESTS)

    def test_the_blocks_carry_formulas_as_written(self) -> None:
        self.assertIn('public let formula: String', MODEL)
        self.assertIn("CalculatorOutput(label: label, formula: formula", MODEL)
        self.assertIn("SimulatePile(name: name, formula: formula", MODEL)
        # An axis end may be a formula, so it is kept as an expression rather than parsed as a number.
        self.assertIn("static func expressionText(_ value: BlocksJSON) -> String", MODEL)
        self.assertIn("BlocksFormula.evaluate(output.formula, values: scope)", 
                      (ROOT / "Sources" / "DuneCards" / "BlocksInteractive.swift").read_text(encoding="utf-8"))

    def test_a_failed_formula_is_shown_and_not_hidden(self) -> None:
        interactive = (ROOT / "Sources" / "DuneCards" / "BlocksInteractive.swift").read_text(encoding="utf-8")
        self.assertIn("private var refusal: String?", interactive)
        self.assertIn("return failure.sentence", interactive)
        self.assertIn("Text(verbatim: refusal)", interactive)


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
