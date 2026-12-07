import Foundation
import ImageIO
import SwiftUI

#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

/// A picture that arrived as bytes, decoded once into a thumbnail and then drawn for free.
///
/// **Why this is not `Image(imageBytes:)`.** A transcript row's body runs on every model change, and
/// while a turn streams that is about twenty-five times a second. Building an image from its `Data`
/// in that body (`NSImage(data:)` / `UIImage(data:)`) is cheap to write and ruinous to run: the
/// decode does not happen at the initialiser, it happens when the layer first needs pixels — inside
/// SwiftUI's image preparation, *synchronously*, while the next transaction waits on it. A 1170×2532
/// screenshot in one row was enough to pin the Mac's main thread and hold the app near 100 % CPU for
/// the whole turn (sampled 2026-12-07: `_SwiftUIProxyImage finish` blocked, PNG decode on the
/// prepare-image queues).
///
/// So the decode happens once per attachment, off the body, downsampled to the size a thumbnail is
/// actually drawn at (`CGImageSourceCreateThumbnailAtIndex`, which never materialises the full-size
/// bitmap), and the result is kept. The second body pass and every pass after it are a dictionary
/// lookup and an `Image` wrapper.
///
/// Keyed by the attachment's id — the same bytes under the same id are the same picture — and by the
/// pixel budget, because the transcript's 96 pt box (132 pt on the phone) and the composer's
/// 26 pt strip want different ones. Full-size bytes are untouched: a press opens `ImageViewer`, which reads the original `Data`.
public enum AttachmentThumbnailImages {

    /// Long enough for a scrolling transcript of screenshots, small enough to stay a thumbnail cache.
    private static let cache: NSCache<NSString, Cached> = {
        let cache = NSCache<NSString, Cached>()
        cache.countLimit = 64
        return cache
    }()

    private final class Cached {
        #if canImport(UIKit)
        let image: UIImage
        init(_ image: UIImage) { self.image = image }
        #elseif canImport(AppKit)
        let image: NSImage
        init(_ image: NSImage) { self.image = image }
        #endif
    }

    /// One thumbnail, ready to draw, or nil when the bytes are not a picture this platform can read.
    ///
    /// `maxPixel` is the longest side in device pixels, not points: pass the drawn side times the
    /// display's scale, so a Retina thumbnail is sharp and a 3× budget is wasted on a 1× display
    /// rather than decoded twice.
    public static func image(id: String, data: Data, maxPixel: Int) -> Image? {
        guard !data.isEmpty else { return nil }
        let key = "\(id)#\(maxPixel)" as NSString
        if let hit = cache.object(forKey: key) {
            return SwiftUI.Image(cached: hit.image)
        }
        guard let decoded = thumbnail(data: data, maxPixel: maxPixel) else { return nil }
        let entry = Cached(decoded)
        cache.setObject(entry, forKey: key)
        return SwiftUI.Image(cached: entry.image)
    }

    private static func thumbnail(data: Data, maxPixel: Int) -> PlatformImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let options: [CFString: Any] = [
            // Always, not `IfAbsent`: an embedded thumbnail is a different picture (a camera's
            // preview, an EXIF rotation baked in), and this is the picture the row promised.
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            // EXIF orientation, so a portrait screenshot is not drawn on its side.
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceThumbnailMaxPixelSize: max(1, maxPixel),
            // Decode now, on this call, rather than leaving the work for the first draw that needs
            // it — that first draw is where the old path blocked a transaction.
            kCGImageSourceShouldCacheImmediately: true,
        ]
        guard let thumbnail = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else {
            return nil
        }
        #if canImport(UIKit)
        return UIImage(cgImage: thumbnail)
        #elseif canImport(AppKit)
        // Half the pixels as the point size: a 2× representation, which is what a Mac or Retina
        // display draws and what keeps the box sharp without ever scaling the full-size bitmap.
        return NSImage(cgImage: thumbnail,
                       size: NSSize(width: thumbnail.width / 2, height: thumbnail.height / 2))
        #else
        return nil
        #endif
    }

    #if canImport(UIKit)
    private typealias PlatformImage = UIImage
    #elseif canImport(AppKit)
    private typealias PlatformImage = NSImage
    #endif
}

#if canImport(UIKit) || canImport(AppKit)
private extension Image {
    /// The platform image as SwiftUI's, without branching at every call site — the same door
    /// `Image(imageBytes:)` used to be, but fed a picture that has already been decoded.
    init(cached image: PlatformImage) {
        #if canImport(UIKit)
        self.init(uiImage: image)
        #elseif canImport(AppKit)
        self.init(nsImage: image)
        #endif
    }

    #if canImport(UIKit)
    typealias PlatformImage = UIImage
    #elseif canImport(AppKit)
    typealias PlatformImage = NSImage
    #endif
}
#endif
