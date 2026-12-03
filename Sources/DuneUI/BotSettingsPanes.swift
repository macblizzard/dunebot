import DuneKit
import SwiftUI
import UniformTypeIdentifiers

/// The two roster-wide settings the owner asked for on 2026-11-15: the soul a new bot starts from,
/// and a JSON copy of every bot's configuration that can rebuild the roster on a fresh install.

/// The default soul: one text, on the host, with Dunebot's own as the fallback.
public struct DefaultSoulPane: View {
    private let current: String
    private let builtIn: String?
    private let present: Bool
    private let readFailed: Bool
    private let isBusy: Bool
    private let showsHeading: Bool
    private let save: (String) async -> String?
    private let onChange: () async -> Void

    @State private var text: String
    @State private var status: String?
    @State private var working = false
    /// The built-in text this pane has seen, kept so Clear can show it again on a host whose answer
    /// after the clear does not repeat it. Nil until the host has served one.
    @State private var seenBuiltIn: String?

    /// The editor's height: six to eight lines at the body size.
    ///
    /// **Fixed**, not a minimum. A `TextEditor` given a minimum height grows to fill whatever it is
    /// handed, so in the Mac's Bots pane the box took the rest of the panel (reported with a
    /// screenshot, 2026-12-01). Eight lines is enough to read the instructions; the editor scrolls
    /// inside itself past that.
    ///
    /// A fixed height on the `TextEditor` is only half of it — see the comment on the pane's own
    /// `.fixedSize` below, which is what stops the row growing the box around it.
    private static let editorHeight: CGFloat = 148

    /// - Parameters:
    ///   - current: the text `GET /v1/bot-defaults` serves in `soul.text` — the owner's saved
    ///     default, or the built-in the host is serving while nothing is saved.
    ///   - builtIn: the host's own default, when it names one. Used when `current` is empty, so a
    ///     fresh host still shows the instructions a new bot will get.
    ///   - present: whether the owner has saved a default of their own. This is what the line above
    ///     the box reports, not whether there is text to show.
    ///   - readFailed: whether the last read of the defaults failed. The box then stays empty
    ///     rather than showing a stale or invented paragraph.
    ///   - showsHeading: whether this pane draws its own "What a new bot starts from" title. The
    ///     phone's Settings row has no header of its own, so it keeps one; the Mac's Bots list
    ///     names the section in the list header instead, so passing `false` there is what stops the
    ///     same sentence being said twice.
    public init(current: String,
                builtIn: String?,
                present: Bool,
                readFailed: Bool = false,
                isBusy: Bool = false,
                showsHeading: Bool = true,
                save: @escaping (String) async -> String?,
                onChange: @escaping () async -> Void) {
        self.current = current
        self.builtIn = builtIn
        self.present = present
        self.readFailed = readFailed
        self.isBusy = isBusy
        self.showsHeading = showsHeading
        self.save = save
        self.onChange = onChange
        _text = State(initialValue: Self.shownText(saved: current,
                                                  builtIn: builtIn,
                                                  readFailed: readFailed))
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if showsHeading {
                Text("What a new bot starts from")
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
            }
            Text(provenance)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            TextEditor(text: $text)
                .font(TypeScale.font(TypeScale.md))
                .foregroundStyle(Tokens.textPrimary)
                .scrollContentBackground(.hidden)
                .frame(height: Self.editorHeight)
                .padding(8)
                .background(RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                    .fill(Tokens.surface))
                .overlay(RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                    .stroke(Tokens.border, lineWidth: 1))
                .overlay(alignment: .topLeading) {
                    if text.isEmpty {
                        Text("Type the instructions a new bot should start with.")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textDim)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 10)
                            .allowsHitTesting(false)
                    }
                }

            HStack(spacing: 10) {
                Button {
                    Task { await commit(reset: false) }
                } label: {
                    Text("Save")
                        .font(TypeScale.font(TypeScale.md, weight: .semibold))
                }
                .buttonStyle(.borderedProminent)
                .tint(Tokens.accent)
                .disabled(working || isBusy || text.isEmpty)
                .duneFocusQuiet()

                Button {
                    Task { await commit(reset: true) }
                } label: {
                    Text("Reset to Dunebot's default")
                        .font(TypeScale.font(TypeScale.md))
                }
                .buttonStyle(.plain)
                .foregroundStyle(Tokens.textMuted)
                .disabled(working || isBusy || !present)
                .duneFocusQuiet()

                Spacer(minLength: 0)

                Text("\(text.count)")
                    .font(TypeScale.font(Tokens.rosterMeta))
                    .foregroundStyle(Tokens.textDim)
                    .monospacedDigit()
            }

            if let status {
                Text(status)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 4)
        // The text arrives after the pane is first built — `loadBotDefaults()` runs in the screen's
        // `.task`, which starts after the first render. A `State(initialValue:)` is read once, so
        // the box stayed empty with the host's text sitting in `botDefaults` (reported with a
        // screenshot, 2026-12-03). Following the host's text by identity is what fills it whenever
        // the answer lands, whichever provenance it has; `initial: true` also covers a pane built
        // after the answer was already in the model.
        .onChange(of: hostText, initial: true) { followHostText() }
        // The pane's own vertical size, not the row's.
        //
        // This is the half a fixed editor height cannot do. In the Mac's Bots list this pane is the
        // content of a `Section` inside a `List`, and a `List` row is proposed the rest of the
        // panel's height; a `VStack` with a `TextEditor` in it accepts that proposal, so the
        // rounded box drawn around the editor grew with the row even though the editor itself was
        // 148 pt tall. `fixedSize(vertical:)` makes the pane report its ideal height, so the row
        // has nothing left to hand it and Save / Reset / the count sit under the box they belong
        // to.
        .fixedSize(horizontal: false, vertical: true)
    }

    /// What the host is serving, with the built-in as the fallback when the saved text is empty.
    ///
    /// A failed read is different from an empty answer: the box must not keep text from before a
    /// failed read, and it must not fill itself with a paragraph the app made up.
    private var hostText: String {
        Self.shownText(saved: current, builtIn: builtIn, readFailed: readFailed)
    }

    /// Whether the owner has written this default, rather than the host serving its built-in.
    private var hasSavedDefault: Bool {
        present && !current.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// The one line that tells the owner where the text in the box came from.
    private var provenance: String {
        if readFailed { return "The defaults could not be read." }
        if hasSavedDefault { return "Your default — new bots start from this" }
        if !hostText.isEmpty { return "Built into this host — edit it and Save to make it yours" }
        // The host answered with no text at all: say that plainly rather than claim a built-in
        // paragraph the app does not have.
        return "No default yet — type the instructions a new bot should start with."
    }

    private static func shownText(saved: String, builtIn: String?, readFailed: Bool) -> String {
        if readFailed { return "" }
        let hasSaved = !saved.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        if hasSaved { return saved }
        return builtIn ?? ""
    }

    /// Put the host's answer in the box, and remember the built-in so a clear can restore it.
    private func followHostText() {
        if let builtIn, !builtIn.isEmpty { seenBuiltIn = builtIn }
        if !hasSavedDefault, !hostText.isEmpty { seenBuiltIn = hostText }
        if readFailed {
            text = ""
        } else if hostText.isEmpty {
            // A clear makes the host answer with no saved text. The built-in a new bot would still
            // get is the one this pane saw before the clear, not a blank box.
            text = seenBuiltIn ?? ""
        } else {
            text = hostText
        }
    }

    private func commit(reset: Bool) async {
        working = true
        defer { working = false }
        let outgoing = reset ? "" : text
        if let failure = await save(outgoing) {
            status = failure
            return
        }
        // A clear removes the owner's text, so the box has to read the host again to learn what a
        // new bot now starts from.
        await onChange()
        status = reset
            ? "Cleared. New bots start from this host's built-in again, and the box shows it above."
            : "Saved. New bots start from this."
    }
}

/// A JSON copy of every bot's config — name, description, soul, memory, notes, routines — and the
/// way back in. Deliberately no conversations: this rebuilds a roster, it does not replay history.
public struct BackupPane: View {
    private let botCount: Int
    private let export: () async -> Data?
    private let preview: (Data, BotImportMode) async -> (BackupImportResult?, String?)
    private let apply: (Data, BotImportMode) async -> (BackupImportResult?, String?)
    private let prompt: () async -> String?

    @State private var exporting = false
    @State private var importing = false
    @State private var document: BackupFile?
    @State private var status: String?
    @State private var writing = false

    @State private var picked: Data?
    @State private var plan: BackupImportResult?
    @State private var mode: BotImportMode = .merge
    @State private var confirming = false

    public init(botCount: Int,
                export: @escaping () async -> Data?,
                preview: @escaping (Data, BotImportMode) async -> (BackupImportResult?, String?),
                apply: @escaping (Data, BotImportMode) async -> (BackupImportResult?, String?),
                prompt: @escaping () async -> String?) {
        self.botCount = botCount
        self.export = export
        self.preview = preview
        self.apply = apply
        self.prompt = prompt
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Back up your bots")
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
            Text("\(botCount) bot\(botCount == 1 ? "" : "s") — name, description, soul, memory, notes and routines. Conversations are not included: this is for setting up a fresh Dunebot install.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 10) {
                Button {
                    Task { await startExport() }
                } label: {
                    Text(writing ? "Reading" : "Export")
                        .font(TypeScale.font(TypeScale.md, weight: .semibold))
                }
                .buttonStyle(.borderedProminent)
                .tint(Tokens.accent)
                .disabled(writing)
                .duneFocusQuiet()

                Button {
                    importing = true
                } label: {
                    Text("Import")
                        .font(TypeScale.font(TypeScale.md))
                }
                .buttonStyle(.plain)
                .foregroundStyle(Tokens.textMuted)
                .disabled(writing)
                .duneFocusQuiet()

                Button {
                    Task { await copyPrompt() }
                } label: {
                    Text("Prompt for another platform")
                        .font(TypeScale.font(TypeScale.md))
                }
                .buttonStyle(.plain)
                .foregroundStyle(Tokens.textMuted)
                .disabled(writing)
                .duneFocusQuiet()

                Spacer(minLength: 0)
            }

            if let status {
                Text(status)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 4)
        .fileExporter(isPresented: $exporting,
                      document: document,
                      contentType: .json,
                      defaultFilename: "dunebot-bots") { result in
            if case .failure(let error) = result {
                status = "Could not write the file: \(error.localizedDescription)"
            } else {
                status = "Saved."
            }
        }
        // `.item` as well as json and zip: a file that reached the owner's Files app without an
        // extension (an export saved as a bare name, a copy that lost its suffix) is otherwise greyed
        // out in the picker and cannot be chosen at all. The host still decides whether the bytes are
        // a backup, and says so when they are not — a locked picker tells the owner nothing.
        .fileImporter(isPresented: $importing,
                      allowedContentTypes: [.json, .zip, .item]) { result in
            Task { await runImport(result) }
        }
        // The plan is shown before anything is written: an import that silently created, replaced or skipped
        // bots is the one thing this screen must never do.
        .confirmationDialog("Import these bots?", isPresented: $confirming, titleVisibility: .visible) {
            ForEach(BotImportMode.allCases) { option in
                Button(option.title) { Task { await applyPicked(option) } }
                .duneFocusQuiet()
            }
            Button("Cancel", role: .cancel) {}
            .duneFocusQuiet()
        } message: {
            Text(plan.map { "\($0.preview). Pick how to treat bots that already exist here." }
                 ?? "Reading the file…")
        }
    }

    private func startExport() async {
        writing = true
        defer { writing = false }
        guard let data = await export() else {
            status = "The host did not answer with a backup."
            return
        }
        document = BackupFile(data: data)
        exporting = true
    }

    private func runImport(_ result: Result<URL, Error>) async {
        switch result {
        case .failure(let error):
            status = "Could not read that file: \(error.localizedDescription)"
        case .success(let url):
            // A file the owner picked outside the app's container: the access is scoped, and short.
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            do {
                let data = try Data(contentsOf: url)
                picked = data
                writing = true
                let (outcome, failure) = await preview(data, mode)
                writing = false
                if let failure {
                    status = failure
                    return
                }
                guard let outcome else {
                    status = "The host did not answer."
                    return
                }
                plan = outcome
                confirming = true
            } catch {
                status = "Could not read that file: \(error.localizedDescription)"
            }
        }
    }

    /// Hand the owner the text that makes another product's bot produce a file this host reads.
    ///
    /// Served by the host rather than written into the app: the schema and the prompt change together, and a
    /// prompt that describes a format the host refuses is worse than no prompt.
    private func copyPrompt() async {
        writing = true
        defer { writing = false }
        guard let text = await prompt() else {
            status = "The host did not answer with a prompt."
            return
        }
        #if canImport(UIKit)
        UIPasteboard.general.string = text
        #elseif canImport(AppKit)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #endif
        status = "Copied. Paste it into the other platform's bot, then import the zip it gives you."
    }

    private func applyPicked(_ chosen: BotImportMode) async {
        guard let file = picked else { return }
        writing = true
        defer { writing = false }
        let (outcome, failure) = await apply(file, chosen)
        if let failure {
            status = failure
            return
        }
        guard let outcome else {
            status = "The host did not answer."
            return
        }
        status = summary(outcome)
    }

    /// What to tell the owner: what was made, what was left alone, and that routines need a restart.
    private func summary(_ outcome: BackupImportResult) -> String {
        var parts: [String] = []
        if !outcome.created.isEmpty {
            parts.append("created \(outcome.created.map(\.profile).joined(separator: ", "))")
        }
        if !outcome.updated.isEmpty {
            parts.append("filled in \(outcome.updated.count) bot\(outcome.updated.count == 1 ? "" : "s")")
        }
        if outcome.skipped.isEmpty == false {
            parts.append("skipped \(outcome.skipped.count)")
        }
        if outcome.icons.isEmpty == false {
            parts.append("restored \(outcome.icons.count) icon\(outcome.icons.count == 1 ? "" : "s")")
        }
        if parts.isEmpty { parts.append("nothing to change — every bot here already has its own copy") }
        if outcome.restartRequired {
            parts.append("restart the host for the restored routines to run")
        }
        let sentence = parts.joined(separator: "; ")
        return sentence.prefix(1).uppercased() + sentence.dropFirst() + "."
    }
}

/// A tiny file document wrapper: the export is bytes the app already has.
public struct BackupFile: FileDocument {
    public static var readableContentTypes: [UTType] { [.zip, .json] }
    public var data: Data

    public init(data: Data = Data()) { self.data = data }

    public init(configuration: ReadConfiguration) throws {
        data = configuration.file.regularFileContents ?? Data()
    }

    public func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: data)
    }
}
