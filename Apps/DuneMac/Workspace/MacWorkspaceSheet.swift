import AppKit
import SwiftUI
import PDFKit
import UniformTypeIdentifiers
import DuneAppKit
import DuneKit
import DuneUI

/// One choice in the Library, whichever half the file came from: the bot's workspace, or the
/// host's shared store. One selection for the whole sheet, so the list has one highlight and the
/// pane draws whichever file is chosen.
private enum LibrarySelection: Hashable {
    case workspace(WorkspaceFile.ID)
    case shared(HostFile.ID)
}

/// The bot's workspace on the Mac: the list on the left, the document on the right.
///
/// A sheet rather than a pane, because a document is something you open, read and close — the chat
/// beside it would only be in the way. Same read-only rule as the phone for the bot's workspace:
/// nothing there renames, moves or deletes, so a drag cannot tidy away a file a bot is still writing.
/// The shared store keeps its own Delete, which the host mints the file's link around.
struct MacWorkspaceSheet: View {
    let bot: Bot
    let client: WorkspaceClient
    /// The host's own file store, read for this bot only. The Library is the one place the owner
    /// sees a bot's shared files, so the section lives here rather than in Settings.
    @ObservedObject var model: AppModel

    @Environment(\.dismiss) private var dismiss
    @State private var listing: WorkspaceListing?
    @State private var selection: LibrarySelection?
    @State private var failure: String?
    @State private var handoffFailure: String?
    @State private var isLoading = true
    @State private var query = ""

    private var files: [WorkspaceFile] {
        let all = listing?.files ?? []
        guard !query.trimmingCharacters(in: .whitespaces).isEmpty else { return all }
        return all.filter { $0.name.localizedCaseInsensitiveContains(query) }
    }

    private var written: [WorkspaceFile] { files.filter(\.isFromBot) }
    private var sent: [WorkspaceFile] { files.filter { !$0.isFromBot } }

    private var selectedWorkspace: WorkspaceFile? {
        guard case let .workspace(id)? = selection else { return nil }
        return (listing?.files ?? []).first { $0.id == id }
    }

    private var selectedShared: HostFile? {
        guard case let .shared(id)? = selection else { return nil }
        return model.hostFiles.first { $0.id == id && $0.bot == bot.id }
    }

    /// The shared half of the sheet's one selection, for the rows `FilesPane` draws.
    private var sharedSelectionID: HostFile.ID? {
        if case let .shared(id)? = selection { return id }
        return nil
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            if isLoading {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let failure, listing == nil {
                VStack(spacing: 12) {
                    Image(systemName: "folder.badge.questionmark")
                        .font(.system(size: 30, weight: .light))
                        .foregroundStyle(Tokens.textSecondary)
                    Text(failure).font(TypeScale.font(TypeScale.md))
                        .foregroundStyle(Tokens.textSecondary)
                    Button("Try again") { Task { await load() } }
                    .duneFocusQuiet()
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                HSplitView {
                    list.frame(minWidth: 240, idealWidth: 280)
                    viewer.frame(minWidth: 380)
                }
            }
        }
        .frame(width: 880, height: 560)
        .background(Tokens.canvas)
        .task { await load() }
        .alert("Could not open the file", isPresented: Binding(
            get: { handoffFailure != nil },
            set: { if !$0 { handoffFailure = nil } }
        )) {
            Button("OK") { handoffFailure = nil }
                .duneFocusQuiet()
        } message: {
            Text(handoffFailure ?? "")
        }
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image(systemName: "folder")
                .foregroundStyle(Tokens.textSecondary)
            VStack(alignment: .leading, spacing: 1) {
                Text("Library · \(bot.displayName)")
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                Text("What it prepared, and what you sent it")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
            }
            Spacer()
            TextField("Filter", text: $query)
                .textFieldStyle(.roundedBorder)
                .frame(width: 160)
            Button {
                Task { await load() }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            .buttonStyle(.plain)
            .help("Refresh the workspace")
            .duneFocusQuiet()
            Button("Done") { dismiss() }
                .keyboardShortcut(.defaultAction)
                .duneFocusQuiet()
        }
        .padding(.horizontal, 16)
        .frame(height: 52)
    }

    private var list: some View {
        List(selection: $selection) {
            if !written.isEmpty {
                Section("Written by \(bot.displayName)") {
                    ForEach(written) { file in
                        row(file)
                            .tag(LibrarySelection.workspace(file.id))
                            .simultaneousGesture(TapGesture(count: 2).onEnded {
                                openExternally(file)
                            })
                    }
                }
            }
            if !sent.isEmpty {
                Section("You sent") {
                    ForEach(sent) { file in
                        row(file)
                            .tag(LibrarySelection.workspace(file.id))
                            .simultaneousGesture(TapGesture(count: 2).onEnded {
                                openExternally(file)
                            })
                    }
                }
            }
            // The host's shared store, beside the home listing: one Library per bot, and one
            // place its shared files are drawn. `GET /v1/files?bot=` is the only source.
            Section("Files \(bot.displayName) shared with you") {
                FilesPane(files: model.hostFiles,
                          readFailed: model.hostFilesReadFailed,
                          isBusy: model.rosterBusy,
                          bot: bot.id,
                          showsHeading: false,
                          onOpen: { file in selection = .shared(file.id) },
                          onOpenExternally: { openShared($0) },
                          selectedID: sharedSelectionID,
                          reload: { await model.loadHostFiles(bot: bot.id) },
                          remove: { await model.deleteHostFile($0) })
            }
            if files.isEmpty {
                // The shared store may still have rows above; this line is about the workspace
                // halves only, so it does not claim the whole Library is empty.
                Text(listing?.truncated == true ? "No match in the most recent files." : "No documents from \(bot.displayName) yet.")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
            }
        }
        .listStyle(.sidebar)
    }

    private func row(_ file: WorkspaceFile) -> some View {
        HStack(spacing: 9) {
            Image(systemName: file.symbolName)
                .font(.system(size: 13))
                .foregroundStyle(Tokens.accentText)
                .frame(width: 18)
            VStack(alignment: .leading, spacing: 1) {
                Text(file.name)
                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text("\(file.sizeDescription) · \(file.whenText())")
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textSecondary)
            }
        }
        .padding(.vertical, 2)
        .help(file.path)
    }

    @ViewBuilder
    private var viewer: some View {
        if let file = selectedWorkspace {
            MacWorkspaceDocumentView(file: file, profile: bot.id, client: client)
        } else if let file = selectedShared {
            MacSharedDocumentView(file: file,
                                  onOpen: { openShared(file) },
                                  remove: { await model.deleteHostFile(file) },
                                  onDeleted: { selection = nil })
        } else {
            VStack(spacing: 10) {
                Image(systemName: "doc.text.magnifyingglass")
                    .font(.system(size: 28, weight: .light))
                    .foregroundStyle(Tokens.textSecondary)
                Text("Pick a document")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textSecondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func load() async {
        isLoading = listing == nil
        failure = nil
        // One appearance reads both halves: the workspace listing and the host's shared store.
        // Reading the store here rather than inside the section keeps the two apps identical, and
        // keeps a bot with only shared files from looking empty.
        await model.loadHostFiles(bot: bot.id)
        do {
            listing = try await client.list(profile: bot.id)
            if selection == nil, let first = listing?.files.first {
                selection = .workspace(first.id)
            }
        } catch let error as WorkspaceError {
            failure = error.errorDescription
        } catch {
            failure = error.localizedDescription
        }
        isLoading = false
    }

    /// The Finder habit: a double click hands the file to the app that owns it, and what a single
    /// click did — the preview in the pane — stays where it is.
    private func openExternally(_ file: WorkspaceFile) {
        Task {
            do {
                let bytes = try await client.data(profile: bot.id, file: file).bytes
                try FileHandoff.open(bytes, named: file.name)
            } catch {
                handoffFailure = error.localizedDescription
            }
        }
    }

    /// A shared file's bytes come from the host's signed link, the same one its Download opens.
    private func openShared(_ file: HostFile) {
        guard let url = file.url else {
            handoffFailure = "The host answered no link for \(file.name)."
            return
        }
        Task {
            do {
                var request = URLRequest(url: url)
                request.timeoutInterval = 30
                let (bytes, response) = try await URLSession.shared.data(for: request)
                guard let http = response as? HTTPURLResponse,
                      (200..<300).contains(http.statusCode) else {
                    handoffFailure = "The host did not send this file."
                    return
                }
                try FileHandoff.open(bytes, named: file.name)
            } catch {
                handoffFailure = error.localizedDescription
            }
        }
    }
}

/// One document, rendered as what it is.
struct MacWorkspaceDocumentView: View {
    let file: WorkspaceFile
    let profile: String
    let client: WorkspaceClient

    @State private var bytes: Data?
    @State private var failure: String?
    @State private var isLoading = true

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Text(file.name)
                    .font(TypeScale.font(TypeScale.sm, weight: .medium))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer()
                Text("\(file.sizeDescription) · \(file.kind.uppercased())")
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textSecondary)
                // The phone hands the file to the share sheet; a Mac saves a copy, which is the same
                // gesture and the one a desktop actually offers. It fetches for itself, so it works
                // for a kind of file the viewer will not preview.
                Button("Save…") { saveToDisk() }
                    .font(TypeScale.font(TypeScale.sm))
                    .buttonStyle(.plain)
                    .foregroundStyle(Tokens.accentText)
                    .fixedSize()
                    .help("Save a copy…")
                    .duneFocusQuiet()
            }
            .padding(.horizontal, 14)
            .frame(height: 34)
            Divider()
            content
        }
        .task(id: file.id) { await load() }
    }

    @ViewBuilder
    private var content: some View {
        if isLoading {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let failure {
            VStack(spacing: 8) {
                Image(systemName: "exclamationmark.triangle")
                    .foregroundStyle(Tokens.textSecondary)
                Text(failure)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 24)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let bytes {
            rendered(bytes)
        } else {
            Color.clear
        }
    }

    @ViewBuilder
    private func rendered(_ data: Data) -> some View {
        if file.isPDF, let document = PDFDocument(data: data) {
            MacPDFView(document: document)
        } else if file.isImage, let image = NSImage(data: data) {
            ScrollView([.horizontal, .vertical]) {
                Image(nsImage: image)
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: .infinity)
                    .padding(12)
            }
        } else if file.isText, let text = String(data: data, encoding: .utf8) {
            ScrollView {
                Text(text)
                    .font(.system(size: 12.5, design: .monospaced))
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(16)
            }
        } else {
            VStack(spacing: 8) {
                Image(systemName: "doc")
                    .font(.system(size: 26, weight: .light))
                    .foregroundStyle(Tokens.textSecondary)
                Text("No preview for this kind of file")
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(Tokens.textSecondary)
                Text("\(file.sizeDescription) · open it on the host, or ask \(profile) to convert it.")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    /// Write the document wherever the user picks, fetching it first when the viewer never needed
    /// the bytes (a `.zip`, a `.mov` — anything without a preview).
    private func saveToDisk() {
        Task {
            var data = bytes
            if data == nil {
                do { data = try await client.data(profile: profile, file: file).bytes }
                catch { failure = error.localizedDescription; return }
            }
            guard let data else { return }
            let panel = NSSavePanel()
            panel.nameFieldStringValue = file.name
            panel.canCreateDirectories = true
            guard panel.runModal() == .OK, let url = panel.url else { return }
            do { try data.write(to: url, options: .atomic) }
            catch { failure = "could not write \(url.lastPathComponent): \(error.localizedDescription)" }
        }
    }

    private func load() async {
        bytes = nil
        failure = nil
        guard file.previewable || file.isText else { isLoading = false; return }
        isLoading = true
        do {
            bytes = try await client.data(profile: profile, file: file).bytes
        } catch let error as WorkspaceError {
            failure = error.errorDescription
        } catch {
            failure = error.localizedDescription
        }
        isLoading = false
    }
}

/// A file from the host's shared store, drawn in the Library's right-hand pane.
///
/// Same bytes as its Download — the host's signed link, over `URLSession` — so nothing here needs
/// the workspace client or a second route. A kind this app cannot lay out is named, sized, and left
/// with Download and Open rather than fetched first to discover it cannot be drawn. "Open" and a
/// double click are the same handoff: a temp copy, to the app that owns the file.
struct MacSharedDocumentView: View {
    let file: HostFile
    let onOpen: () -> Void
    /// `nil` on success, or the sentence to show.
    let remove: () async -> String?
    let onDeleted: () -> Void

    @Environment(\.openURL) private var openURL
    @State private var bytes: Data?
    @State private var failure: String?
    @State private var note: String?
    @State private var status: String?
    @State private var isLoading = true
    @State private var pendingDelete = false

    /// The same ceiling `HostFileViewer` uses: a preview is worth a few seconds, not a minute.
    private static let previewLimit: Int64 = 24 * 1024 * 1024

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            verbs
            Divider()
            content
        }
        .task(id: file.id) { await load() }
        .confirmationDialog("Delete this file?",
                            isPresented: $pendingDelete,
                            titleVisibility: .visible) {
            Button("Delete", role: .destructive) {
                Task {
                    if let failure = await remove() {
                        status = failure
                    } else {
                        onDeleted()
                    }
                }
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) {}
                .duneFocusQuiet()
        } message: {
            Text("Anyone holding a link to \(file.name) will no longer be able to download it.")
        }
    }

    private var header: some View {
        HStack(spacing: 8) {
            Image(systemName: file.symbolName)
                .font(.system(size: 13))
                .foregroundStyle(Tokens.textSecondary)
            Text(file.name)
                .font(TypeScale.font(TypeScale.sm, weight: .medium))
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 6)
            Text("\(file.sizeText) · \(file.kind.uppercased())")
                .font(TypeScale.font(TypeScale.micro))
                .foregroundStyle(Tokens.textSecondary)
        }
        .padding(.horizontal, 14)
        .frame(height: 34)
    }

    private var verbs: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 14) {
                if let url = file.url {
                    Button("Copy link") { copy(url) }
                        .duneFocusQuiet()
                        .foregroundStyle(Tokens.textSecondary)
                    Button("Download") { openURL(url) }
                        .duneFocusQuiet()
                        .foregroundStyle(Tokens.accentText)
                    Button("Open") { onOpen() }
                        .duneFocusQuiet()
                        .foregroundStyle(Tokens.textSecondary)
                        .help("Open a copy in its usual app")
                } else {
                    Text("The host answered no link")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textMuted)
                }
                Spacer(minLength: 6)
                Button("Delete") { pendingDelete = true }
                    .duneFocusQuiet()
                    .foregroundStyle(Tokens.textMuted)
            }
            .buttonStyle(.plain)
            .font(TypeScale.font(TypeScale.sm))
            .duneFocusQuiet()
            .padding(.horizontal, 14)
            .frame(height: 30)

            if let status {
                Text(status)
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textMuted)
                    .padding(.horizontal, 14)
                    .padding(.bottom, 4)
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        if isLoading {
            ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let failure {
            VStack(spacing: 8) {
                Image(systemName: "exclamationmark.triangle")
                    .foregroundStyle(Tokens.textSecondary)
                Text(failure)
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal, 24)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let bytes {
            rendered(bytes)
        } else {
            noPreview(note ?? "There is no preview for this kind of file.")
        }
    }

    @ViewBuilder
    private func rendered(_ data: Data) -> some View {
        switch file.preview {
        case .pdf:
            if let document = PDFDocument(data: data) {
                MacPDFView(document: document)
            } else {
                noPreview("This PDF could not be read.")
            }
        case .image:
            if let image = NSImage(data: data) {
                ScrollView([.horizontal, .vertical]) {
                    Image(nsImage: image)
                        .resizable()
                        .scaledToFit()
                        .frame(maxWidth: .infinity)
                        .padding(12)
                }
            } else {
                noPreview("This image could not be read.")
            }
        case .markdown:
            if let text = String(data: data, encoding: .utf8)
                ?? String(data: data, encoding: .isoLatin1) {
                HostMarkdownView(text: text)
            } else {
                noPreview("This file has no readable text.")
            }
        case .text:
            if let text = String(data: data, encoding: .utf8)
                ?? String(data: data, encoding: .isoLatin1) {
                ScrollView {
                    Text(text)
                        .font(.system(size: 12.5, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(16)
                }
            } else {
                noPreview("This file has no readable text.")
            }
        case .other:
            noPreview("There is no preview for this kind of file.")
        }
    }

    private func noPreview(_ reason: String) -> some View {
        VStack(spacing: 8) {
            Image(systemName: "doc")
                .font(.system(size: 26, weight: .light))
                .foregroundStyle(Tokens.textSecondary)
            Text(file.name)
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
                .multilineTextAlignment(.center)
                .lineLimit(3)
                .truncationMode(.middle)
            Text(file.sizeText)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
            Text(reason)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if file.url != nil {
                HStack(spacing: 12) {
                    Button("Download") { if let url = file.url { openURL(url) } }
                        .duneFocusQuiet()
                        .foregroundStyle(Tokens.accentText)
                    Button("Open") { onOpen() }
                        .duneFocusQuiet()
                        .foregroundStyle(Tokens.textSecondary)
                }
                .buttonStyle(.plain)
                .font(TypeScale.font(TypeScale.sm))
                .fixedSize()
                .padding(.top, 6)
            }
        }
        .padding(28)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func copy(_ url: URL) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(url.absoluteString, forType: .string)
        status = "Copied the link."
    }

    private func load() async {
        bytes = nil
        failure = nil
        note = nil
        guard file.preview != .other else {
            isLoading = false
            return
        }
        guard file.size <= Self.previewLimit else {
            let limit = ByteCountFormatter.string(fromByteCount: Self.previewLimit, countStyle: .file)
            note = "It is larger than \(limit), so it is not previewed here."
            isLoading = false
            return
        }
        guard let url = file.url else {
            failure = "The host answered this file without a link."
            isLoading = false
            return
        }
        isLoading = true
        do {
            var request = URLRequest(url: url)
            request.timeoutInterval = 30
            let (data, response) = try await URLSession.shared.data(for: request)
            guard let http = response as? HTTPURLResponse,
                  (200..<300).contains(http.statusCode) else {
                failure = "The host did not send this file."
                isLoading = false
                return
            }
            bytes = data
        } catch {
            failure = "The host did not send this file."
        }
        isLoading = false
    }
}

/// A temp copy with the file's own name and extension, handed to the app that owns it. The Finder's
/// double click is this same handoff, so the two never disagree about what "open" means.
private enum FileHandoff {
    static func open(_ data: Data, named name: String) throws {
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("Dunebot-Handoff", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let leaf = (name as NSString).lastPathComponent
        let url = folder.appendingPathComponent(leaf.isEmpty ? "file" : leaf)
        try data.write(to: url, options: .atomic)
        NSWorkspace.shared.open(url)
    }
}

/// `PDFView` on macOS, wrapped: it owns its own scrolling and zoom.
private struct MacPDFView: NSViewRepresentable {
    let document: PDFDocument

    func makeNSView(context: Context) -> PDFView {
        let view = PDFView()
        view.document = document
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.displayDirection = .vertical
        return view
    }

    func updateNSView(_ view: PDFView, context: Context) {
        if view.document !== document { view.document = document }
    }
}
