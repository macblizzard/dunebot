import Foundation
import DuneKit

/// Complete, inspectable details for one tool call, built once from its canonical payload.
///
/// `TranscriptEntry.ToolDetail` keeps the full arguments and result separately from the row's
/// ~80-character display summary. This model never promotes that summary to a full command: when
/// the host supplied no arguments it says so explicitly. JSON result payloads keep both their
/// readable body and the raw JSON (when they differ) so error/exit fields remain available.
public struct ToolDetailsContent: Equatable, Sendable {
    public enum Status: String, Equatable, Sendable {
        case running, completed, failed, cancelled

        public var label: String {
            switch self {
            case .running: return "Running"
            case .completed: return "Completed"
            case .failed: return "Failed"
            case .cancelled: return "Cancelled"
            }
        }
    }

    public let name: String
    public let status: Status
    /// The whole invocation (arguments) exactly as supplied; nil when the host did not give it.
    public let invocation: String?
    /// A labelled short preview only — never presented as the full invocation.
    public let summary: String?
    /// The readable result/output, if one exists.
    public let output: String?
    /// The raw stored result JSON when it carries more than the unwrapped readable body.
    public let rawResult: String?
    public let exitCode: Int?
    public let duration: String?
    public let notes: [String]
    public let rowSummary: String

    public static let missingInvocation = "Full command/arguments were not provided by the host."
    public static let runningPlaceholder = "Waiting for output"
    public static let emptyOutputPlaceholder = "No output was returned."

    public var invocationPlaceholder: String? { invocation == nil ? Self.missingInvocation : nil }
    public var outputPlaceholder: String? {
        guard output == nil else { return nil }
        return status == .running ? Self.runningPlaceholder : Self.emptyOutputPlaceholder
    }
    public var copyInvocationText: String? { invocation }
    public var copyOutputText: String? { output ?? rawResult }

    public static func make(entry: TranscriptEntry, isRunning: Bool = false) -> ToolDetailsContent {
        let detail = entry.tool
        let name = nonempty(detail?.name) ?? fallbackName(entry.text)
        let invocation = nonempty(detail?.args)
        let context = nonempty(detail?.context)
        let rawContent = nonempty(detail?.content)
        let payload = ToolPayload.remembered(rawContent)
        let readable = nonempty(payload?.body)
        let output = readable ?? rawContent
        let rawResult = (payload != nil && readable != nil && readable != rawContent) ? rawContent : nil
        let failed = rawContent.map { ToolPayload.rememberedFailure($0) } ?? false
        let text = entry.text.lowercased()
        let cancelled = !isRunning && !failed && (text.contains("cancelled") || text.contains("canceled"))
        let status: Status = isRunning ? .running : failed ? .failed : cancelled ? .cancelled : .completed
        let summary = context ?? ToolPayload.headline(raw: invocation)
        let pieces = entry.text.components(separatedBy: " · ")
        let duration = pieces.dropFirst().first(where: looksLikeDuration)
        return ToolDetailsContent(name: name,
                                  status: status,
                                  invocation: invocation,
                                  summary: summary,
                                  output: output,
                                  rawResult: rawResult,
                                  exitCode: payload?.exitCode,
                                  duration: duration,
                                  notes: payload?.notes ?? [],
                                  rowSummary: entry.text)
    }

    private static func nonempty(_ value: String?) -> String? {
        guard let value, !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return value
    }

    private static func fallbackName(_ rowText: String) -> String {
        let head = rowText.components(separatedBy: " · ").first?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let isName = !head.isEmpty && head.count <= 32 && !head.contains(" ") && !head.contains("\n")
        return isName ? head : "Tool"
    }

    private static func looksLikeDuration(_ piece: String) -> Bool {
        let trimmed = piece.trimmingCharacters(in: .whitespaces)
        if trimmed.hasSuffix("ms"), Double(trimmed.dropLast(2)) != nil { return true }
        if trimmed.hasSuffix("s"), Double(trimmed.dropLast()) != nil { return true }
        return false
    }
}
