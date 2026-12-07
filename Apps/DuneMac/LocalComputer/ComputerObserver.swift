import AppKit
import CoreGraphics
import Foundation
import ScreenCaptureKit

/// The image and window metadata returned by one `computer.observe` call.
struct ComputerObservation: Codable, Sendable {
    let frameID: String
    let capturedAt: Double
    let width: Int
    let height: Int
    let format: String
    let imageBase64: String
    let activeWindow: ComputerWindow?

    var byteCount: Int { imageBase64.count * 3 / 4 }
}

struct ComputerWindow: Codable, Sendable {
    let title: String
    let owner: String
    let bundleID: String?
    let bounds: [String: Double]
}

/// A still of the display at the requested moment.
///
/// ScreenCaptureKit takes the pixels. The original CoreGraphics window-image call is not a
/// fallback: on macOS 27 it answers nil (or blocks) even when Screen Recording is granted, which
/// read as a missing permission and took the whole command channel down with it. SCScreenshotManager
/// is the supported one-shot capture, and it reports refusal as a normal error. Window metadata
/// still comes from CGWindowList, matched to the frontmost app. The image is downsampled and
/// JPEG-encoded so a bot can receive it over the socket without a multi-megabyte transfer.
final class ComputerObserver {
    static let shared = ComputerObserver()
    private let maxDimension: CGFloat = 1600
    private let compression: CFTimeInterval = 0.7

    func observe() async throws -> ComputerObservation {
        let content: SCShareableContent
        do {
            content = try await SCShareableContent.excludingDesktopWindows(false,
                                                                          onScreenWindowsOnly: true)
        } catch {
            throw ComputerPermissionError.missing(.screenRecording)
        }
        let displayID = CGMainDisplayID()
        guard let display = content.displays.first(where: { $0.displayID == displayID })
                ?? content.displays.first else {
            throw ComputerPermissionError.missing(.screenRecording)
        }
        let filter = SCContentFilter(display: display, excludingWindows: [])
        let configuration = SCStreamConfiguration()
        // Capture at the size this type ships (1600 px on the long edge), not the panel's native
        // 5K: the JPEG is downsampled to that anyway, and a smaller capture is less to allocate.
        let scale = min(1, maxDimension / CGFloat(max(display.width, display.height)))
        configuration.width = max(1, Int(CGFloat(display.width) * scale))
        configuration.height = max(1, Int(CGFloat(display.height) * scale))
        configuration.showsCursor = false

        let raw: CGImage
        do {
            raw = try await SCScreenshotManager.captureImage(contentFilter: filter,
                                                             configuration: configuration)
        } catch {
            // -3801 is ScreenCaptureKit's userDeclined: the grant is missing, so say which one.
            let failure = error as NSError
            if failure.domain == "SCStreamErrorDomain" && failure.code == -3801 {
                throw ComputerPermissionError.missing(.screenRecording)
            }
            throw ObservationError.captureFailed(error.localizedDescription)
        }
        let scaled = downsample(raw)
        let bitmap = NSBitmapImageRep(cgImage: scaled)
        guard let jpeg = bitmap.representation(using: .jpeg,
                                               properties: [.compressionFactor: compression]) else {
            throw ObservationError.encodeFailed
        }
        return ComputerObservation(
            frameID: UUID().uuidString,
            capturedAt: Date().timeIntervalSince1970,
            width: scaled.width,
            height: scaled.height,
            format: "jpeg",
            imageBase64: jpeg.base64EncodedString(),
            activeWindow: Self.activeWindow())
    }

    private func downsample(_ image: CGImage) -> CGImage {
        let scale = min(1, maxDimension / CGFloat(max(image.width, image.height)))
        if scale == 1 { return image }
        let width = max(1, Int(CGFloat(image.width) * scale))
        let height = max(1, Int(CGFloat(image.height) * scale))
        guard let context = CGContext(data: nil, width: width, height: height,
                                      bitsPerComponent: 8, bytesPerRow: 0,
                                      space: image.colorSpace ?? CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: image.bitmapInfo) else { return image }
        context.interpolationQuality = .high
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return context.makeImage() ?? image
    }

    private static func activeWindow() -> ComputerWindow? {
        let frontmost = NSWorkspace.shared.frontmostApplication
        guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                    kCGNullWindowID) as? [[String: Any]] else { return nil }
        let match = list.first { entry in
            guard let layer = entry[kCGWindowLayer as String] as? Int, layer == 0 else { return false }
            let owner = entry[kCGWindowOwnerName as String] as? String ?? ""
            return frontmost.map { owner == $0.localizedName || owner == $0.executableURL?.lastPathComponent } ?? false
        } ?? list.first { ($0[kCGWindowLayer as String] as? Int) == 0 }
        guard let match else { return nil }
        let bounds = match[kCGWindowBounds as String] as? [String: Any] ?? [:]
        return ComputerWindow(
            title: match[kCGWindowName as String] as? String ?? "",
            owner: match[kCGWindowOwnerName as String] as? String ?? "",
            bundleID: frontmost?.bundleIdentifier,
            bounds: ["x": bounds["X"] as? Double ?? 0,
                     "y": bounds["Y"] as? Double ?? 0,
                     "width": bounds["Width"] as? Double ?? 0,
                     "height": bounds["Height"] as? Double ?? 0])
    }
}

private enum ObservationError: LocalizedError {
    case encodeFailed
    case captureFailed(String)

    var errorDescription: String? {
        switch self {
        case .encodeFailed: return "The screen could not be encoded as JPEG."
        case .captureFailed(let reason): return "The screen could not be captured: \(reason)"
        }
    }
}
