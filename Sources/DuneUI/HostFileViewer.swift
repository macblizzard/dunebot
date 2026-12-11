import DuneKit
import Foundation
import SwiftUI

#if canImport(UIKit)
import PDFKit
import UIKit
#elseif canImport(AppKit)
import AppKit
import PDFKit
#endif

/// One file from the host's shared store, opened where it is listed.
///
/// A row's Download leaves the app for the browser, and that is the right verb for keeping a file.
/// It is not the right verb for *looking* at one: the owner asked for both — "the files in library
/// should be viewable inside the library as well as download possibility just like it is on
/// A row in the Library opens its bytes here instead of hopping to a browser: an image is drawn,
/// a Markdown document is formatted, ordinary text is drawn as source, a PDF is laid out page by
/// page by PDFKit, and a kind this app cannot lay out says so in one line and keeps the Download
/// verb — refusing a preview is not refusing the file.
///
/// The bytes come from the same signed link the row's Download opens, over `URLSession`. The viewer
/// therefore adds no route and no credential of its own, and a row the host answered without a link
/// never opens it at all (`FilesPane` checks `file.url` first).
///
/// Nothing is fetched for a kind that cannot be previewed, and nothing above `previewLimit` is
/// fetched either: a phone pulling a 100 MB archive over the tailnet to discover it has no preview
/// is a download the owner did not ask for.
public struct HostFileViewer: View {
    public let file: HostFile
    private let onClose: () -> Void

    @Environment(\.openURL) private var openURL
    /// `nil` while loading, and for a kind that is not fetched at all.
    @State private var bytes: Data?
    /// One sentence, and nothing else drawn under it.
    @State private var failure: String?
    /// Why a file that *could* have been drawn was not — the size limit, so far.
    @State private var note: String?
    @State private var isLoading = true

    /// The largest file the viewer will pull just to draw it. The host stores up to 100 MB; a
    /// preview is worth a few seconds, not a minute. `HostFile.size` is the host's `i64`.
    public static let previewLimit: Int64 = 24 * 1024 * 1024

    public init(file: HostFile, onClose: @escaping () -> Void) {
        self.file = file
        self.onClose = onClose
    }

    public var body: some View {
        VStack(spacing: 0) {
            header
            Hairline()
            content
        }
        .frame(minWidth: 340, minHeight: 280)
        #if os(macOS)
        .frame(width: 680, height: 560)
        #endif
        .background(Tokens.canvas)
        .task { await load() }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("File viewer: \(file.name)")
    }

    // MARK: Chrome

    private var header: some View {
        HStack(spacing: 10) {
            Image(systemName: file.symbolName)
                .font(.system(size: 14))
                .foregroundStyle(Tokens.textSecondary)
            VStack(alignment: .leading, spacing: 1) {
                Text(file.name)
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                Text(file.sizeText)
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.textMuted)
            }
            Spacer(minLength: 8)
            if let url = file.url {
                // The same verb, and the same link, as the row: looking and keeping are separate
                // decisions, and neither is hidden behind the other.
                Button("Download") { openURL(url) }
                    .buttonStyle(.plain)
                    .font(TypeScale.font(TypeScale.label))
                    .foregroundStyle(Tokens.accentText)
                    .duneFocusQuiet()
            }
            Button {
                onClose()
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(Tokens.textSecondary)
                    .frame(width: 30, height: 30)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .keyboardShortcut(.cancelAction)
            .duneFocusQuiet()
            .accessibilityLabel("Close the file")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
    }

    // MARK: The body

    @ViewBuilder
    private var content: some View {
        if isLoading {
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let failure {
            // One line and nothing else: a failed fetch has no rows to draw.
            Text(failure)
                .font(TypeScale.font(TypeScale.md))
                .foregroundStyle(Tokens.textSecondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .padding(24)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let bytes {
            preview(bytes)
        } else {
            noPreview(note ?? "There is no preview for this kind of file.")
        }
    }

    @ViewBuilder
    private func preview(_ data: Data) -> some View {
        switch file.preview {
        case .pdf:
            if let document = PDFDocument(data: data) {
                HostPDFView(document: document)
                    .ignoresSafeArea(edges: .bottom)
            } else {
                noPreview("This PDF could not be read.")
            }
        case .image:
            if let image = Self.image(from: data) {
                ScrollView([.horizontal, .vertical]) {
                    image
                        .resizable()
                        .interpolation(.high)
                        .scaledToFit()
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .padding(12)
                }
            } else {
                noPreview("This image could not be read.")
            }
        case .markdown:
            if let text = Self.text(from: data) {
                HostMarkdownView(text: text)
            } else {
                noPreview("This file has no readable text.")
            }
        case .text:
            if let text = Self.text(from: data) {
                ScrollView {
                    Text(text)
                        .font(.system(size: 13, design: .monospaced))
                        .foregroundStyle(Tokens.textPrimary)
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

    /// The honest answer for a `.docx`, an archive, or a file over the preview limit: the name,
    /// the size, why it is not drawn, and the verb that still works.
    private func noPreview(_ reason: String) -> some View {
        VStack(spacing: 8) {
            Image(systemName: "doc")
                .font(.system(size: 30, weight: .light))
                .foregroundStyle(Tokens.textSecondary)
            Text(file.name)
                .font(TypeScale.font(TypeScale.md, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .multilineTextAlignment(.center)
                .lineLimit(3)
                .truncationMode(.middle)
            Text(file.sizeText)
                .font(TypeScale.font(TypeScale.label))
                .foregroundStyle(Tokens.textMuted)
            Text(reason)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textSecondary)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if let url = file.url {
                DuneButton("Download", kind: .primary, size: .small) { openURL(url) }
                    .fixedSize()
                    .padding(.top, 6)
            }
        }
        .padding(28)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // MARK: Fetching

    /// The bytes, once, for the kinds that are drawn. Anything else is never fetched: the size
    /// alone decides, so the row's Download stays the way to keep it.
    private func load() async {
        guard file.preview != .other else {
            isLoading = false
            return
        }
        guard file.size <= Self.previewLimit else {
            // The size is the reason, so say it: a blank "no preview" over a 40 MB scan reads like
            // a broken viewer rather than a deliberate choice.
            let limit = ByteCountFormatter.string(fromByteCount: Self.previewLimit, countStyle: .file)
            note = "It is larger than \(limit), so it is not previewed here."
            isLoading = false
            return
        }
        guard let url = file.url else {
            failure = "The host answered this file without a link, so it cannot be opened here."
            isLoading = false
            return
        }
        do {
            var request = URLRequest(url: url)
            request.timeoutInterval = 30
            let (data, response) = try await URLSession.shared.data(for: request)
            guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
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

    // MARK: Decoding

    static func image(from data: Data) -> Image? {
        #if os(macOS)
        guard let image = NSImage(data: data) else { return nil }
        return Image(nsImage: image)
        #else
        guard let image = UIImage(data: data) else { return nil }
        return Image(uiImage: image)
        #endif
    }

    /// UTF-8, then Latin-1: a text file saved by an old host is still worth reading, and losing a
    /// line to a stray byte is worse than a wrong accent.
    static func text(from data: Data) -> String? {
        String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1)
    }
}

/// `PDFView` is a platform view and owns its own scrolling and zoom; SwiftUI has no page layout
/// for a PDF, so the two platforms are wrapped around the one class that does.
#if canImport(UIKit)
private struct HostPDFView: UIViewRepresentable {
    let document: PDFDocument

    func makeUIView(context: Context) -> PDFView {
        let view = PDFView()
        view.document = document
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.displayDirection = .vertical
        view.backgroundColor = .clear
        return view
    }

    func updateUIView(_ view: PDFView, context: Context) {
        if view.document !== document { view.document = document }
    }
}
#elseif canImport(AppKit)
private struct HostPDFView: NSViewRepresentable {
    let document: PDFDocument

    func makeNSView(context: Context) -> PDFView {
        let view = PDFView()
        view.document = document
        view.autoScales = true
        view.displayMode = .singlePageContinuous
        view.displayDirection = .vertical
        view.backgroundColor = .clear
        return view
    }

    func updateNSView(_ view: PDFView, context: Context) {
        if view.document !== document { view.document = document }
    }
}
#endif
