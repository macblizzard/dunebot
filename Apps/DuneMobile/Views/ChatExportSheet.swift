import SwiftUI
import DuneKit
import DuneUI

/// Share Chat: export the loaded conversation as Markdown, HTML or JSON and hand it to the system
/// share sheet. One screen with a format picker and a preview, generated from the real rows.
struct ChatExportSheet: View {
    let botName: String
    let hostName: String
    let entries: [TranscriptEntry]

    @Environment(\.dismiss) private var dismiss
    @State private var format: Format = .markdown
    @State private var fileURL: URL?

    enum Format: String, CaseIterable, Identifiable {
        case markdown = "Markdown"
        case html = "HTML"
        case json = "JSON"
        var id: String { rawValue }
        var ext: String {
            switch self { case .markdown: return "md"; case .html: return "html"; case .json: return "json" }
        }
    }

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 12) {
                Picker("Format", selection: $format) {
                    ForEach(Format.allCases) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented)
                .duneFocusQuiet()
                Text("\(entries.count) messages from your chat with \(botName)")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textMuted)
                ScrollView {
                    Text(document)
                        .font(.system(size: 12, design: .monospaced))
                        .foregroundStyle(Tokens.textSecondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .textSelection(.enabled)
                        .padding(12)
                }
                .background(Tokens.surface.opacity(0.6), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Tokens.border.opacity(0.5), lineWidth: 0.5))
                if let fileURL {
                    ShareLink(item: fileURL) {
                        Label("Share \(format.rawValue) file", systemImage: "square.and.arrow.up")
                            .font(TypeScale.font(TypeScale.md, weight: .semibold))
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 11)
                            .background(Tokens.accent, in: RoundedRectangle(cornerRadius: 13, style: .continuous))
                            .foregroundStyle(Color.white)
                    }
                    .duneFocusQuiet()
                    .accessibilityIdentifier("exportShareLink")
                }
                Spacer(minLength: 0)
            }
            .padding(16)
            .background(Tokens.canvas)
            .navigationTitle("Share Chat")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                        .duneFocusQuiet()
                }
            }
            .task(id: format) { writeFile() }
        }
    }

    private var document: String {
        switch format {
        case .markdown: return markdown
        case .html: return html
        case .json: return json
        }
    }

    private var markdown: String {
        var lines = ["# Conversation with \(botName)", "", "Exported from Dunebot · host \(hostName)", ""]
        for entry in entries where entry.role == .user || entry.role == .assistant || entry.presentation == .commentary {
            if let bot = entry.botMessage {
                lines.append("**\(bot.isOutgoing ? botName : bot.from) → \(bot.isOutgoing ? bot.to : botName):** \(bot.text)")
            } else if entry.role == .user {
                lines.append("**You:** \(entry.text)")
            } else if entry.presentation == .commentary {
                lines.append("_\(entry.text)_")
            } else {
                lines.append("**\(botName):** \(entry.text)")
            }
            lines.append("")
        }
        return lines.joined(separator: "\n")
    }

    private var html: String {
        let body = entries.compactMap { entry -> String? in
            if let bot = entry.botMessage {
                return "<p><strong>\(escape(bot.isOutgoing ? botName : bot.from)) → \(escape(bot.isOutgoing ? bot.to : botName)):</strong> \(escape(bot.text))</p>"
            }
            guard entry.role == .user || entry.role == .assistant else { return nil }
            let who = entry.role == .user ? "You" : botName
            return "<p><strong>\(escape(who)):</strong> \(escape(entry.text).replacingOccurrences(of: "\n", with: "<br>"))</p>"
        }.joined(separator: "\n")
        return "<!doctype html><html><head><meta charset=\"utf-8\"><title>Conversation with \(escape(botName))</title></head><body><h1>Conversation with \(escape(botName))</h1><p>Exported from Dunebot · host \(escape(hostName))</p>\(body)</body></html>"
    }

    private var json: String {
        let rows: [[String: String]] = entries.compactMap { entry in
            guard entry.role == .user || entry.role == .assistant else { return nil }
            return ["role": entry.role == .user ? "user" : "assistant",
                    "author": entry.role == .user ? "You" : botName,
                    "text": entry.text]
        }
        let object: [String: Any] = ["bot": botName, "host": hostName,
                                     "exported_at": ISO8601DateFormatter().string(from: Date()),
                                     "messages": rows]
        if let data = try? JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys]),
           let text = String(data: data, encoding: .utf8) { return text }
        return "{}"
    }

    private func escape(_ text: String) -> String {
        text.replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
    }

    private func writeFile() {
        let safeBot = botName.lowercased().filter { $0.isLetter || $0.isNumber } .prefix(24)
        let url = FileManager.default.temporaryDirectory
            .appendingPathComponent("dunebot-\(safeBot.isEmpty ? "chat" : String(safeBot))-export.\(format.ext)")
        do {
            try document.write(to: url, atomically: true, encoding: .utf8)
            fileURL = url
        } catch {
            fileURL = nil
        }
    }
}
