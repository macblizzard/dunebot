import Foundation

/// The closed formula grammar a `calculator` and a `simulate` block are evaluated with.
///
/// `docs/BLOCKS.md` names the whole language: numbers, ids, `+ - * / ^ ( ) < > ==`, `min`, `max`,
/// `round(x, n)`, `abs`, `if(c, a, b)`, and eight financial helpers. There is no other call — an
/// unknown function is refused *by name*, because a bot that wrote `npv(…)` has to learn that `npv`
/// does not exist, and a silent zero would teach it the opposite.
///
/// The grammar, in precedence order (loosest first):
///
///     comparison     := additive ( ('<' | '>' | '==') additive )*
///     additive       := multiplicative ( ('+' | '-') multiplicative )*
///     multiplicative := power ( ('*' | '/') power )*
///     power          := unary ( '^' power )?          — right-associative
///     unary          := '-' unary | primary
///     primary        := number | name | name '(' args ')' | '(' comparison ')'
///
/// A comparison yields `1` or `0` so it can be fed to `if`, which is the only reason the language has
/// comparisons at all.
///
/// The financial helpers are ordinary arithmetic with a definition each — written down once here and
/// pinned in `fixtures/blocks/formulas.json`, which the web surface is checked against too:
///
/// * `emi(p, rate, years)` — the monthly payment on `p` at `rate`% a year over `years`.
/// * `sip(monthly, rate, years)` — the value of `monthly` paid at the start of each month.
/// * `sip_value(monthly, rate, after)` — `sip` with different argument names, so a document that
///   names the last argument `after` reads the same.
/// * `pct(part, whole)` — `part` as a percentage of `whole`; 0 when `whole` is 0.
/// * `balance(p, rate, years, after)` — what is still owed after `after` years of that loan.
/// * `principal_paid(…)` / `interest_paid(…)` — the two halves of what has been paid by then.
/// * `prepay_years(p, rate, years, extra)` — years saved by paying `extra` at the end of every year.
/// * `prepay_interest(…)` — interest saved by the same.
public enum BlocksFormula {

    /// A refusal, always with a sentence: the caller draws it, so a formula that cannot be evaluated
    /// says so instead of drawing a zero.
    public struct Failure: Error, Equatable, LocalizedError, Sendable {
        public let sentence: String
        /// A stable diagnostic shared by the native and browser formula corpus. Keep it
        /// separate from the sentence, which the card draws in natural language.
        public let reason: String

        public init(_ sentence: String, reason: String? = nil) {
            self.sentence = sentence
            self.reason = reason ?? sentence
        }

        public var errorDescription: String? { sentence }
    }

    /// Every call the grammar has. `docs/BLOCKS.md` names them; this list is what the guard reads.
    public static let functions: [String] = [
        "abs", "balance", "emi", "if", "interest_paid", "max", "min", "pct",
        "prepay_interest", "prepay_years", "principal_paid", "round", "sip", "sip_value",
    ]

    /// The operators the grammar has, as the spec writes them.
    public static let operators: [String] = ["+", "-", "*", "/", "^", "(", ")", "<", ">", "=="]

    // MARK: - Entry points

    public static func evaluate(_ expression: String,
                                values: [String: Double] = [:]) -> Result<Double, Failure> {
        let node: Node
        do {
            var lexer = Lexer(expression)
            let tokens = try lexer.run()
            var parser = Parser(tokens: tokens)
            node = try parser.parse()
        } catch let failure as Failure {
            return .failure(failure)
        } catch {
            return .failure(Failure("this formula could not be read"))
        }

        do {
            let result = try Evaluator(values: values).value(of: node)
            guard result.isFinite else { return .failure(Failure("this formula has no finite value")) }
            return .success(result)
        } catch let failure as Failure {
            return .failure(failure)
        } catch {
            return .failure(Failure("this formula could not be evaluated"))
        }
    }

    /// The same, with one more name bound — an axis end or a series evaluated at `x`.
    public static func evaluate(_ expression: String,
                                values: [String: Double],
                                named name: String,
                                at value: Double) -> Result<Double, Failure> {
        var scope = values
        scope[name] = value
        return evaluate(expression, values: scope)
    }

    /// A number, or nil. For a chart, where a gap is drawn as a gap and a sentence would be noise.
    public static func value(_ expression: String,
                             values: [String: Double] = [:],
                             named name: String? = nil,
                             at point: Double = 0) -> Double? {
        let result: Result<Double, Failure>
        if let name {
            result = evaluate(expression, values: values, named: name, at: point)
        } else {
            result = evaluate(expression, values: values)
        }
        if case .success(let number) = result { return number }
        return nil
    }

    // MARK: - Tokens

    enum Token: Equatable {
        case number(Double)
        case name(String)
        case symbol(String)
    }

    struct Lexer {
        private let text: [Character]
        private var index = 0

        init(_ expression: String) {
            text = Array(expression)
        }

        mutating func run() throws -> [Token] {
            var tokens: [Token] = []
            while index < text.count {
                let character = text[index]
                if character == " " || character == "\t" || character == "\n" || character == "\r" {
                    index += 1
                    continue
                }
                if character.isNumber || character == "." {
                    tokens.append(.number(try number()))
                    continue
                }
                if character.isLetter || character == "_" {
                    tokens.append(.name(name()))
                    continue
                }
                if character == "=" {
                    // Only `==` exists: a single `=` is a typo, and saying so is the helpful answer.
                    guard index + 1 < text.count, text[index + 1] == "=" else {
                        throw Failure("`=` is not an operator here — did you mean `==`?", reason: "single =")
                    }
                    index += 2
                    tokens.append(.symbol("=="))
                    continue
                }
                let symbol = String(character)
                if ["+", "-", "*", "/", "^", "(", ")", "<", ">", ","].contains(symbol) {
                    index += 1
                    tokens.append(.symbol(symbol))
                    continue
                }
                throw Failure("`\(symbol)` is not part of a formula")
            }
            return tokens
        }

        private mutating func number() throws -> Double {
            var literal = ""
            var seenDot = false
            var seenExponent = false
            while index < text.count {
                let character = text[index]
                if character.isNumber {
                    literal.append(character)
                    index += 1
                } else if character == ".", !seenDot, !seenExponent {
                    seenDot = true
                    literal.append(character)
                    index += 1
                } else if (character == "e" || character == "E"), !seenExponent, !literal.isEmpty {
                    seenExponent = true
                    literal.append(character)
                    index += 1
                    if index < text.count, text[index] == "+" || text[index] == "-" {
                        literal.append(text[index])
                        index += 1
                    }
                } else {
                    break
                }
            }
            guard let value = Double(literal), value.isFinite else {
                throw Failure("`\(literal)` is not a number")
            }
            return value
        }

        private mutating func name() -> String {
            var literal = ""
            while index < text.count {
                let character = text[index]
                guard character.isLetter || character.isNumber || character == "_" else { break }
                literal.append(character)
                index += 1
            }
            return literal
        }
    }

    // MARK: - The tree

    indirect enum Node: Equatable {
        case number(Double)
        case name(String)
        case call(String, [Node])
        case binary(String, Node, Node)
        case negate(Node)
    }

    struct Parser {
        private let tokens: [Token]
        private var index = 0

        init(tokens: [Token]) {
            self.tokens = tokens
        }

        mutating func parse() throws -> Node {
            guard !tokens.isEmpty else { throw Failure("this formula is empty") }
            let node = try comparison()
            guard index == tokens.count else {
                throw Failure("this formula has more after `\(describe(tokens[index]))`")
            }
            return node
        }

        private func describe(_ token: Token) -> String {
            switch token {
            case .number(let value): return BlocksFormat.number(value)
            case .name(let name): return name
            case .symbol(let symbol): return symbol
            }
        }

        private var current: Token? {
            index < tokens.count ? tokens[index] : nil
        }

        private mutating func takeSymbol(_ symbol: String) -> Bool {
            if case .symbol(let value)? = current, value == symbol {
                index += 1
                return true
            }
            return false
        }

        private mutating func comparison() throws -> Node {
            var node = try additive()
            while let token = current, case .symbol(let symbol) = token, symbol == "<" || symbol == ">" || symbol == "==" {
                index += 1
                let right = try additive()
                node = .binary(symbol, node, right)
            }
            return node
        }

        private mutating func additive() throws -> Node {
            var node = try multiplicative()
            while let token = current, case .symbol(let symbol) = token, symbol == "+" || symbol == "-" {
                index += 1
                let right = try multiplicative()
                node = .binary(symbol, node, right)
            }
            return node
        }

        private mutating func multiplicative() throws -> Node {
            var node = try power()
            while let token = current, case .symbol(let symbol) = token, symbol == "*" || symbol == "/" {
                index += 1
                let right = try power()
                node = .binary(symbol, node, right)
            }
            return node
        }

        private mutating func power() throws -> Node {
            let base = try unary()
            if takeSymbol("^") {
                // Right-associative: `2^3^2` is `2^(3^2)`, the way it is written on paper.
                let exponent = try power()
                return .binary("^", base, exponent)
            }
            return base
        }

        private mutating func unary() throws -> Node {
            if takeSymbol("-") { return .negate(try unary()) }
            if takeSymbol("+") { return try unary() }
            return try primary()
        }

        private mutating func primary() throws -> Node {
            guard let token = current else { throw Failure("this formula ends too early", reason: "short") }
            switch token {
            case .number(let value):
                index += 1
                return .number(value)

            case .name(let name):
                index += 1
                if takeSymbol("(") {
                    var arguments: [Node] = []
                    if !takeSymbol(")") {
                        repeat {
                            arguments.append(try comparison())
                        } while takeSymbol(",")
                        guard takeSymbol(")") else { throw Failure("`\(name)(` is never closed", reason: "unclosed call") }
                    }
                    return .call(name, arguments)
                }
                return .name(name)

            case .symbol(let symbol):
                if symbol == "(" {
                    index += 1
                    let node = try comparison()
                    guard takeSymbol(")") else { throw Failure("`(` is never closed", reason: "unclosed paren") }
                    return node
                }
                throw Failure("`\(symbol)` cannot start a formula")
            }
        }
    }

    // MARK: - Evaluating

    struct Evaluator {
        let values: [String: Double]

        func value(of node: Node) throws -> Double {
            switch node {
            case .number(let value):
                return value
            case .name(let name):
                guard let value = values[name] else {
                    throw Failure("this formula uses `\(name)`, which nothing gives a value", reason: "no value for \(name)")
                }
                return value
            case .negate(let inner):
                return try -value(of: inner)
            case .binary(let symbol, let left, let right):
                let a = try value(of: left)
                switch symbol {
                case "+": return a + (try value(of: right))
                case "-": return a - (try value(of: right))
                case "*": return a * (try value(of: right))
                case "/":
                    let b = try value(of: right)
                    // Not a silent zero: a formula that divides by zero has a mistake in it, and the
                    // surface says so rather than drawing a number that is not true.
                    guard b != 0 else { throw Failure("this formula divides by zero", reason: "division by zero") }
                    return a / b
                case "^": return pow(a, try value(of: right))
                case "<": return a < (try value(of: right)) ? 1 : 0
                case ">": return a > (try value(of: right)) ? 1 : 0
                case "==": return a == (try value(of: right)) ? 1 : 0
                default: throw Failure("`\(symbol)` is not part of a formula")
                }
            case .call(let name, let arguments):
                let numbers = try arguments.map { try value(of: $0) }
                return try call(name, numbers)
            }
        }

        func call(_ name: String, _ arguments: [Double]) throws -> Double {
            switch name {
            case "min":
                guard let first = arguments.first else { return try arity(name, arguments, 1) }
                return arguments.dropFirst().reduce(first, Swift.min)

            case "max":
                guard let first = arguments.first else { return try arity(name, arguments, 1) }
                return arguments.dropFirst().reduce(first, Swift.max)

            case "abs":
                guard arguments.count == 1 else { return try arity(name, arguments, 1) }
                return abs(arguments[0])

            case "round":
                guard arguments.count == 1 || arguments.count == 2 else {
                    return try arity(name, arguments, 1)
                }
                let places = arguments.count == 2 ? arguments[1] : 0
                let scale = pow(10, places)
                return (arguments[0] * scale).rounded() / scale

            case "if":
                guard arguments.count == 3 else { return try arity(name, arguments, 3) }
                return arguments[0] != 0 ? arguments[1] : arguments[2]

            case "emi":
                guard arguments.count == 3 else { return try arity(name, arguments, 3) }
                return BlocksFormula.emi(arguments[0], arguments[1], arguments[2])

            case "sip", "sip_value":
                guard arguments.count == 3 else { return try arity(name, arguments, 3) }
                return BlocksFormula.sipValue(arguments[0], arguments[1], arguments[2])

            case "pct":
                guard arguments.count == 2 else { return try arity(name, arguments, 2) }
                return arguments[1] == 0 ? 0 : arguments[0] / arguments[1] * 100

            case "balance":
                guard arguments.count == 4 else { return try arity(name, arguments, 4) }
                return BlocksFormula.balance(arguments[0], arguments[1], arguments[2], arguments[3])

            case "principal_paid":
                guard arguments.count == 4 else { return try arity(name, arguments, 4) }
                let owed = BlocksFormula.balance(arguments[0], arguments[1], arguments[2], arguments[3])
                return max(0, arguments[0] - owed)

            case "interest_paid":
                guard arguments.count == 4 else { return try arity(name, arguments, 4) }
                return BlocksFormula.interestPaid(arguments[0], arguments[1], arguments[2], arguments[3])

            case "prepay_years":
                guard arguments.count == 4 else { return try arity(name, arguments, 4) }
                return BlocksFormula.prepayYears(arguments[0], arguments[1], arguments[2], arguments[3])

            case "prepay_interest":
                guard arguments.count == 4 else { return try arity(name, arguments, 4) }
                return BlocksFormula.prepayInterest(arguments[0], arguments[1], arguments[2], arguments[3])

            default:
                // Refused by name, and the sentence shows which name.
                throw Failure("`\(name)` is not a function this grammar has", reason: "unknown function: \(name)")
            }
        }

        /// The refusal for a call with the wrong number of values. Never reached by a valid document;
        /// it exists so a bot's mistake is a sentence rather than a crash.
        private func arity(_ name: String, _ arguments: [Double], _ wanted: Int) throws -> Double {
            throw Failure("`\(name)` takes \(wanted) values, not \(arguments.count)")
        }
    }

    // MARK: - The financial helpers

    /// The monthly payment on `principal` at `annualRate` per cent a year over `years`.
    public static func emi(_ principal: Double, _ annualRate: Double, _ years: Double) -> Double {
        let months = (years * 12).rounded()
        guard months > 0, principal > 0 else { return 0 }
        let rate = annualRate / 100 / 12
        if rate == 0 { return principal / months }
        let growth = pow(1 + rate, months)
        guard growth > 1 else { return principal / months }
        return principal * rate * growth / (growth - 1)
    }

    /// The value of `monthly` paid at the start of each month for `years`, at `annualRate` per cent.
    public static func sipValue(_ monthly: Double, _ annualRate: Double, _ years: Double) -> Double {
        let months = (years * 12).rounded()
        guard months > 0 else { return 0 }
        let rate = annualRate / 100 / 12
        if rate == 0 { return monthly * months }
        let growth = pow(1 + rate, months)
        return monthly * (growth - 1) / rate * (1 + rate)
    }

    /// What is still owed after `after` years of a loan of `principal` over `years`.
    public static func balance(_ principal: Double,
                               _ annualRate: Double,
                               _ years: Double,
                               _ after: Double) -> Double {
        let months = (years * 12).rounded()
        let paid = Swift.max(0, Swift.min(months, (after * 12).rounded()))
        guard months > 0, principal > 0 else { return 0 }
        let payment = emi(principal, annualRate, years)
        let rate = annualRate / 100 / 12
        if rate == 0 { return Swift.max(0, principal - payment * paid) }
        let growth = pow(1 + rate, paid)
        return Swift.max(0, principal * growth - payment * (growth - 1) / rate)
    }

    /// The interest paid by then: what has gone out, less the principal that has come off.
    public static func interestPaid(_ principal: Double,
                                    _ annualRate: Double,
                                    _ years: Double,
                                    _ after: Double) -> Double {
        let months = (years * 12).rounded()
        let paid = Swift.max(0, Swift.min(months, (after * 12).rounded()))
        guard months > 0, principal > 0 else { return 0 }
        let payment = emi(principal, annualRate, years)
        let owed = balance(principal, annualRate, years, after)
        return Swift.max(0, payment * paid - (principal - owed))
    }

    /// What a loan actually costs: `(months paid, interest paid)`.
    ///
    /// A month-by-month walk rather than a closed form, because the yearly extra is what makes the
    /// closed form stop existing. The cap is a hundred years: past that the extra is not paying the
    /// loan off, and an unbounded loop in a view is not something a card may hand the app.
    static func payoff(_ principal: Double,
                       _ annualRate: Double,
                       _ years: Double,
                       _ yearlyExtra: Double) -> (months: Double, interest: Double) {
        let months = (years * 12).rounded()
        guard months > 0, principal > 0 else { return (0, 0) }
        let payment = emi(principal, annualRate, years)
        let rate = annualRate / 100 / 12
        var owed = principal
        var interest = 0.0
        var month = 0.0
        while owed > 0.005, month < 1200 {
            month += 1
            let charged = owed * rate
            var principalPart = payment - charged
            if month.truncatingRemainder(dividingBy: 12) == 0 { principalPart += yearlyExtra }
            if principalPart <= 0 { break }
            if principalPart > owed { principalPart = owed }
            owed -= principalPart
            interest += charged
        }
        return (month, interest)
    }

    public static func prepayYears(_ principal: Double,
                                   _ annualRate: Double,
                                   _ years: Double,
                                   _ yearlyExtra: Double) -> Double {
        guard yearlyExtra > 0 else { return 0 }
        let withExtra = payoff(principal, annualRate, years, yearlyExtra).months
        let scheduled = (years * 12).rounded()
        return Swift.max(0, (scheduled - withExtra) / 12)
    }

    public static func prepayInterest(_ principal: Double,
                                      _ annualRate: Double,
                                      _ years: Double,
                                      _ yearlyExtra: Double) -> Double {
        guard yearlyExtra > 0 else { return 0 }
        let before = payoff(principal, annualRate, years, 0).interest
        let after = payoff(principal, annualRate, years, yearlyExtra).interest
        return Swift.max(0, before - after)
    }
}
