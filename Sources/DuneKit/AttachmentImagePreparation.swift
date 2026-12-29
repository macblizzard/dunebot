import Foundation
import ImageIO
import CoreGraphics
import UniformTypeIdentifiers

/// Shared image preparation for group and individual attachments.
///
/// HEIC/HEIF (and AVIF or any image whose extension does not describe its bytes) are normalized
/// to real JPEG bytes with a matching `.jpg` name, because the host's vision pathway is JPEG/PNG/
/// WebP and a raw HEIC labelled `.jpg` fails on the host. JPEG/PNG/WebP already within budget keep
/// their original bytes when the extension matches. Orientation is baked by ImageIO's transform,
/// and generated JPEGs carry no EXIF/GPS metadata. Unknown/active/animated formats are refused
/// rather than silently flattened; all decoding uses ImageIO thumbnails (never a full 48 MP
/// bitmap on the main thread).
public enum AttachmentImagePreparation {
    public struct Prepared: Sendable {
        public let name: String
        public let data: Data
        public let isImage: Bool
    }

    public enum Failure: Error, LocalizedError, Equatable {
        case invalidImage
        case unsupportedImage(String)
        case tooLarge(Int)
        case empty
        public var errorDescription: String? {
            switch self {
            case .invalidImage: return "That image could not be decoded."
            case .unsupportedImage(let kind): return "\(kind) images are not supported here."
            case .tooLarge(let limit): return "The prepared image is still larger than \(limit / (1024 * 1024)) MB."
            case .empty: return "That file is empty."
            }
        }
    }

    private static let dimensions = [2048, 1600, 1280, 1024]
    private static let qualities = [0.8, 0.6, 0.4]

    public static func prepare(url: URL, name: String, isImage: Bool,
                               limit: Int = 8 * 1024 * 1024) throws -> Prepared {
        guard isImage else { return try plain(name: name, url: url, limit: limit) }
        guard let source = CGImageSourceCreateWithURL(url as CFURL,
                                                      [kCGImageSourceShouldCache: false] as CFDictionary) else {
            throw Failure.invalidImage
        }
        let fileBytes = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
        let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let width = properties?[kCGImagePropertyPixelWidth] as? Int ?? 0
        let height = properties?[kCGImagePropertyPixelHeight] as? Int ?? 0
        let original = try? Data(contentsOf: url, options: .mappedIfSafe)
        return try prepare(source: source, original: original, fileBytes: fileBytes,
                           width: width, height: height, name: name, limit: limit)
    }

    public static func prepare(data: Data, name: String, isImage: Bool,
                               limit: Int = 8 * 1024 * 1024) throws -> Prepared {
        guard !data.isEmpty else { throw Failure.empty }
        guard isImage else {
            guard data.count <= limit else { throw Failure.tooLarge(limit) }
            return Prepared(name: safeName(name), data: data, isImage: false)
        }
        guard let source = CGImageSourceCreateWithData(data as CFData,
                                                       [kCGImageSourceShouldCache: false] as CFDictionary) else {
            throw Failure.invalidImage
        }
        let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        let width = properties?[kCGImagePropertyPixelWidth] as? Int ?? 0
        let height = properties?[kCGImagePropertyPixelHeight] as? Int ?? 0
        return try prepare(source: source, original: data, fileBytes: data.count,
                           width: width, height: height, name: name, limit: limit)
    }

    private static func prepare(source: CGImageSource, original: Data?, fileBytes: Int,
                                width: Int, height: Int, name: String, limit: Int) throws -> Prepared {
        guard let rawType = CGImageSourceGetType(source) else { throw Failure.invalidImage }
        let type = UTType(rawType as String)
        if type?.conforms(to: .gif) == true || type?.conforms(to: .bmp) == true {
            throw Failure.unsupportedImage(type?.preferredFilenameExtension?.uppercased() ?? "Animated")
        }
        let passThrough: (exts: Set<String>, ext: String)
        if type?.conforms(to: .jpeg) == true {
            passThrough = (["jpg", "jpeg"], "jpg")
        } else if type?.conforms(to: .png) == true {
            passThrough = (["png"], "png")
        } else if type?.conforms(to: .webP) == true {
            passThrough = (["webp"], "webp")
        } else {
            // HEIC/HEIF, AVIF, unknown or mismatch: normalize to real JPEG via the bounded ladder.
            passThrough = ([], "jpg")
        }
        let ext = (name as NSString).pathExtension.lowercased()
        if !passThrough.exts.isEmpty, passThrough.exts.contains(ext),
           fileBytes > 0, fileBytes <= limit, let original {
            return Prepared(name: safeName(name), data: original, isImage: true)
        }
        if !passThrough.exts.isEmpty, let original, fileBytes > 0, fileBytes <= limit {
            // Same bytes (JPEG/PNG/WebP) under a misleading or missing extension: correct the name,
            // never relabel PNG as JPEG.
            return Prepared(name: nameByReplacingExtension(name, with: passThrough.ext),
                            data: original, isImage: true)
        }
        // JPEG ladder: first try a high-quality step at the real pixel size (bounded to 4096 so
        // a huge capture never allocates its full bitmap), then the classic downscale ladder.
        var steps: [(Int, Double)] = []
        let longEdge = max(width, height)
        if longEdge > 0 { steps.append((min(longEdge, 4096), 0.85)) }
        for dimension in dimensions {
            for quality in qualities { steps.append((dimension, quality)) }
        }
        for (dimension, quality) in steps {
            guard let data = jpegData(from: source, maxDimension: dimension, quality: quality),
                  !data.isEmpty, data.count <= limit else { continue }
            return Prepared(name: nameByReplacingExtension(name, with: "jpg"), data: data, isImage: true)
        }
        throw Failure.tooLarge(limit)
    }

    private static func plain(name: String, url: URL, limit: Int) throws -> Prepared {
        let values = try url.resourceValues(forKeys: [.fileSizeKey])
        if let size = values.fileSize, size > limit { throw Failure.tooLarge(limit) }
        let data = try Data(contentsOf: url, options: .mappedIfSafe)
        guard !data.isEmpty else { throw Failure.empty }
        guard data.count <= limit else { throw Failure.tooLarge(limit) }
        return Prepared(name: safeName(name), data: data, isImage: false)
    }

    private static func jpegData(from source: CGImageSource, maxDimension: Int, quality: Double) -> Data? {
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: maxDimension,
        ]
        guard let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary) else {
            return nil
        }
        let output = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(output,
                                                                UTType.jpeg.identifier as CFString,
                                                                1, nil) else { return nil }
        CGImageDestinationAddImage(destination, image,
                                   [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return output as Data
    }

    private static func safeName(_ name: String) -> String {
        let base = (name as NSString).lastPathComponent
        let cleaned = base.trimmingCharacters(in: .whitespacesAndNewlines)
        return cleaned.isEmpty ? "attachment" : String(cleaned.prefix(200))
    }

    private static func nameByReplacingExtension(_ name: String, with ext: String) -> String {
        let trimmed = safeName(name)
        let stem = (trimmed as NSString).deletingPathExtension
        let base = stem.isEmpty ? "photo" : stem
        return safeName("\(base).\(ext)")
    }
}
