import SwiftUI
import DuneKit
#if os(iOS)
import QuickLook
import UIKit
#else
import AppKit
#endif

/// File-backed full-screen viewer: pinch/double-tap zoom for images; Quick Look for PDFs and
/// documents on iOS, native open for the Mac. Gesture protection inside the sheet never competes
/// with the room composer.
public struct RoomAttachmentViewer: View {
    public let descriptor: RoomAttachmentDescriptor
    public let url: URL?
    @Environment(\.dismiss) private var dismiss
    @State private var imageData: Data?

    public init(descriptor: RoomAttachmentDescriptor, url: URL?) {
        self.descriptor = descriptor
        self.url = url
    }

    public var body: some View {
        NavigationStack {
            Group {
                if descriptor.kind == "image" {
                    if let imageData, let image = Self.platformImage(imageData) {
                        ZoomableAttachmentImage(image: image)
                    } else {
                        unavailable("Loading image…")
                    }
                } else if let url {
                    #if os(iOS)
                    QuickLookPreview(url: url)
                    #else
                    VStack(spacing: 12) {
                        Image(systemName: "doc.richtext").font(.system(size: 44))
                        Text(descriptor.name).font(.headline)
                        Text(Self.byteLabel(descriptor.byteCount)).foregroundStyle(.secondary)
                        Button("Open") { NSWorkspace.shared.open(url) }
                            .duneFocusQuiet()
                    }
                    #endif
                } else {
                    unavailable("File is not downloaded yet. Go back and tap Load.")
                }
            }
            .navigationTitle(descriptor.name)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                        .duneFocusQuiet()
                }
                if let url {
                    ToolbarItem(placement: .primaryAction) {
                        ShareLink(item: url, preview: SharePreview(descriptor.name)) {
                            Image(systemName: "square.and.arrow.up")
                        }
                        .duneFocusQuiet()
                    }
                }
            }
        }
        .task {
            guard descriptor.kind == "image", imageData == nil, let url else { return }
            imageData = await Task.detached(priority: .userInitiated) {
                try? Data(contentsOf: url, options: .mappedIfSafe)
            }.value
        }
    }

    private func unavailable(_ text: String) -> some View {
        VStack(spacing: 10) {
            Image(systemName: "doc").font(.system(size: 44))
            Text(descriptor.name).font(.headline)
            Text(text).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
        .padding()
    }

    #if os(iOS)
    private static func platformImage(_ data: Data) -> Image? {
        UIImage(data: data).map { Image(uiImage: $0) }
    }
    #else
    private static func platformImage(_ data: Data) -> Image? {
        NSImage(data: data).map { Image(nsImage: $0) }
    }
    #endif

    private static func byteLabel(_ bytes: Int) -> String {
        if bytes < 1024 { return "\(bytes) B" }
        if bytes < 1024 * 1024 { return String(format: "%.1f KB", Double(bytes) / 1024) }
        return String(format: "%.1f MB", Double(bytes) / (1024 * 1024))
    }
}

private struct ZoomableAttachmentImage: View {
    let image: Image
    @State private var scale: CGFloat = 1
    @State private var lastScale: CGFloat = 1

    var body: some View {
        ScrollView([.horizontal, .vertical]) {
            image
                .resizable()
                .scaledToFit()
                .scaleEffect(scale)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .contentShape(Rectangle())
                .onTapGesture(count: 2) {
                    scale = scale > 1 ? 1 : 2.5
                }
                .gesture(
                    MagnificationGesture()
                        .onChanged { value in
                            scale = min(max(lastScale * value, 1), 5)
                        }
                        .onEnded { _ in lastScale = scale }
                )
        }
        .accessibilityLabel("Attachment image preview")
    }
}

#if os(iOS)
private struct QuickLookPreview: UIViewControllerRepresentable {
    let url: URL
    func makeCoordinator() -> Coordinator { Coordinator(url: url) }
    func makeUIViewController(context: Context) -> QLPreviewController {
        let controller = QLPreviewController()
        controller.dataSource = context.coordinator
        return controller
    }
    func updateUIViewController(_ controller: QLPreviewController, context: Context) {
        context.coordinator.url = url
        controller.reloadData()
    }
    final class Coordinator: NSObject, QLPreviewControllerDataSource {
        var url: URL
        init(url: URL) { self.url = url }
        func numberOfPreviewItems(in controller: QLPreviewController) -> Int { 1 }
        func previewController(_ controller: QLPreviewController,
                               previewItemAt index: Int) -> QLPreviewItem {
            url as NSURL
        }
    }
}
#endif
