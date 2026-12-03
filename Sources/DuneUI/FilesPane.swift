import DuneKit
import SwiftUI

/// The host's file store, as the Settings pane draws it on both apps.
///
/// One row per file: its name, how big it is, when it arrived, and three verbs — Copy link, Open,
/// Delete. Nothing here invents an address: `url` is what the host answered, and a row whose `url`
/// is nil says so instead of offering a button to nowhere. Delete asks first, because a link already
/// handed to someone stops working when the file goes.
public struct FilesPane: View {
    private let files: [HostFile]
    private let readFailed: Bool
    private let isBusy: Bool
    private let reload: () async -> Void
    /// `nil` on success, or the sentence to show.
    private let remove: (HostFile) async -> String?

    @Environment(\.openURL) private var openURL
    @State private var pendingDelete: HostFile?
    @State private var status: String?

    public init(files: [HostFile],
                readFailed: Bool,
                isBusy: Bool,
                reload: @escaping () async -> Void,
                remove: @escaping (HostFile) async -> String?) {
        self.files = files
        self.readFailed = readFailed
        self.isBusy = isBusy
        self.reload = reload
        self.remove = remove
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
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

            Text("Files a bot saved on this host. A link downloads on any of your devices without a sign-in; it lasts seven days.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            if readFailed {
                Text("The host did not answer with the file list.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            } else if files.isEmpty {
                Text("No files yet. When a bot shares one, it appears here.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            } else {
                VStack(spacing: 0) {
                    ForEach(files) { file in
                        row(file)
                        if file.id != files.last?.id {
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
        .task { await reload() }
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
            Image(systemName: "doc.fill")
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
                Button("Open") { openURL(url) }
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
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 8)
    }

    private func detail(_ file: HostFile) -> String {
        let when = file.created.formatted(date: .abbreviated, time: .shortened)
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
