import DuneKit
import SwiftUI

/// The host's shared files, as one section of a bot's Library.
///
/// One row per file: its name, how big it is, when it arrived, and three verbs — Copy link,
/// Download, Delete. Nothing here invents an address: `url` is what the host answered, and a row
/// whose `url` is nil says so instead of offering a button to nowhere. Delete asks first, because a
/// link already handed to someone stops working when the file goes.
///
/// A row is also a way in: tapping it opens `HostFileViewer` over the list, so a picture or a PDF is
/// read here rather than in a browser. Only a row with a link opens anything, because the bytes come
/// from that link.
///
/// `bot` narrows the rows to one bot's store. The Library opens it with the bot on screen, so the
/// section is that bot's files and the row can leave the bot's name out; the list itself is still
/// whatever `GET /v1/files?bot=…` answered. `showsHeading: false` is for a caller that already has a
/// section header (the Library), so the same words are not said twice.
///
/// The pane does not load on appear. Its caller does: the Library's own `load()` runs when the
/// Library appears, which is the one moment both answers — the workspace listing and this store —
/// should be read. A `.task` here would only load when this section happened to be laid out, which
/// is how the phone's Library stayed empty for every bot with no workspace files of its own.
public struct FilesPane: View {
    private let files: [HostFile]
    /// The one bot whose files this section draws, or nil for every bot's.
    private let bot: String?
    private let readFailed: Bool
    private let isBusy: Bool
    private let showsHeading: Bool
    private let reload: () async -> Void
    /// `nil` on success, or the sentence to show.
    private let remove: (HostFile) async -> String?

    @Environment(\.openURL) private var openURL
    @State private var pendingDelete: HostFile?
    @State private var viewing: HostFile?
    @State private var status: String?

    public init(files: [HostFile],
                readFailed: Bool,
                isBusy: Bool,
                bot: String? = nil,
                showsHeading: Bool = true,
                reload: @escaping () async -> Void,
                remove: @escaping (HostFile) async -> String?) {
        self.files = files
        self.bot = bot
        self.readFailed = readFailed
        self.isBusy = isBusy
        self.showsHeading = showsHeading
        self.reload = reload
        self.remove = remove
    }

    /// The host's answer, narrowed to the bot this section is about when it names one.
    private var rows: [HostFile] {
        guard let bot else { return files }
        return files.filter { $0.bot == bot }
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if readFailed {
                // One line, and no rows: an empty list after a failed read is not "no files".
                Text("The host did not answer the file list.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            } else if rows.isEmpty {
                // A quiet empty state, not a toolbar over nothing.
                Text("No files yet.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                if showsHeading {
                    HStack(spacing: 10) {
                        Text("Shared files")
                            .font(TypeScale.font(TypeScale.md, weight: .semibold))
                            .foregroundStyle(Tokens.textPrimary)
                        Spacer(minLength: 0)
                        Button {
                            Task { await reload() }
                        } label: {
                            Text(isBusy ? "Reading" : "Refresh")
                                .font(TypeScale.font(TypeScale.md))
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(Tokens.textMuted)
                        .disabled(isBusy)
                        .duneFocusQuiet()
                    }
                }

                Text("Files a bot saved on this host. A link downloads on any of your devices without a sign-in; it lasts seven days.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)

                VStack(spacing: 0) {
                    ForEach(rows) { file in
                        row(file)
                        if file.id != rows.last?.id {
                            Divider().overlay(Tokens.border)
                        }
                    }
                }
                .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                    .fill(Tokens.canvas))
                .overlay(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                    .strokeBorder(Tokens.border, lineWidth: 1))
            }

            if let status {
                Text(status)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.vertical, 4)
        // The viewer rides over the list rather than replacing it: the row, its link and its verbs
        // stay behind, so closing the file lands on the same Library it came from.
        .sheet(item: $viewing) { file in
            HostFileViewer(file: file) { viewing = nil }
                .duneSheetChrome()
        }
        .confirmationDialog("Delete this file?",
                            isPresented: Binding(get: { pendingDelete != nil },
                                                 set: { if !$0 { pendingDelete = nil } }),
                            titleVisibility: .visible) {
            Button("Delete", role: .destructive) {
                guard let file = pendingDelete else { return }
                pendingDelete = nil
                Task {
                    if let failure = await remove(file) {
                        status = failure
                    } else {
                        status = "Deleted \(file.name). Its link no longer works."
                    }
                }
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { pendingDelete = nil }
            .duneFocusQuiet()
        } message: {
            Text(pendingDelete.map { "Anyone holding a link to \($0.name) will no longer be able to download it." }
                 ?? "")
        }
    }

    @ViewBuilder
    private func row(_ file: HostFile) -> some View {
        HStack(spacing: 10) {
            Image(systemName: file.symbolName)
                .font(.system(size: 14))
                .foregroundStyle(Tokens.textMuted)

            VStack(alignment: .leading, spacing: 1) {
                Text(file.name)
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(detail(file))
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)
            }

            Spacer(minLength: 6)

            if let url = file.url {
                Button("Copy link") { copy(url) }
                    .buttonStyle(.plain)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .duneFocusQuiet()
                Button("Download") { openURL(url) }
                    .buttonStyle(.plain)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.accent)
                    .duneFocusQuiet()
            } else {
                // The host answered with a row and no link. Saying so is the only honest row: a
                // guessed address would be a download that fails somewhere else.
                Text("The host answered no link")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            }

            Button("Delete") { pendingDelete = file }
                .buttonStyle(.plain)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .duneFocusQuiet()

            if file.url != nil {
                // The affordance for the row's own tap. A file with no link has no viewer to open,
                // so it draws no chevron either.
                Image(systemName: "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(Tokens.textDim)
            }
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 8)
        // Tapping anywhere but a verb opens the file. The verbs are buttons and take their own
        // taps first, so Download still downloads instead of opening the viewer.
        .contentShape(Rectangle())
        .onTapGesture {
            if file.url != nil { viewing = file }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(file.name), \(file.sizeText). Open it, or use the buttons to copy, download or delete.")
        .accessibilityAction(named: "Open") {
            if file.url != nil { viewing = file }
        }
    }

    private func detail(_ file: HostFile) -> String {
        let when = file.created.formatted(date: .abbreviated, time: .shortened)
        // Inside one bot's Library its own name is the header, so repeating it on every row says
        // nothing. The worldwide list, when there is one, still names the bot.
        guard bot == nil else { return "\(file.sizeText) · \(when)" }
        return "\(file.sizeText) · \(when) · \(file.bot)"
    }

    private func copy(_ url: URL) {
        #if canImport(UIKit)
        UIPasteboard.general.string = url.absoluteString
        #elseif canImport(AppKit)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(url.absoluteString, forType: .string)
        #endif
        status = "Copied the link. It opens the download without a sign-in."
    }
}
