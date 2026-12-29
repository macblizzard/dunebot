import XCTest
import CoreGraphics
import ImageIO
import UniformTypeIdentifiers
@testable import DuneKit

final class AttachmentImagePreparationTests: XCTestCase {
    private func sampleImage() -> CGImage? {
        let width = 4, height = 4
        let space = CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(data: nil, width: width, height: height,
                                  bitsPerComponent: 8, bytesPerRow: width * 4,
                                  space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else {
            return nil
        }
        ctx.setFillColor(CGColor(red: 0.8, green: 0.2, blue: 0.1, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
        return ctx.makeImage()
    }

    private func encode(_ image: CGImage, type: UTType) -> Data? {
        let out = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(out, type.identifier as CFString, 1, nil) else {
            return nil
        }
        CGImageDestinationAddImage(dest, image, nil)
        guard CGImageDestinationFinalize(dest) else { return nil }
        return out as Data
    }

    func test_heic_is_normalized_to_real_jpeg_with_matching_name() throws {
        guard let image = sampleImage() else { throw XCTSkip("no bitmap context") }
        guard let heic = encode(image, type: .heic) else { throw XCTSkip("HEIC encoder unavailable") }
        let prepared = try AttachmentImagePreparation.prepare(
            data: heic, name: "IMG_0001.HEIC", isImage: true)
        XCTAssertTrue(prepared.name.lowercased().hasSuffix(".jpg"))
        XCTAssertEqual(Array(prepared.data.prefix(3)), [0xFF, 0xD8, 0xFF],
                       "HEIC bytes are never relabelled .jpg; they are re-encoded as real JPEG")
        XCTAssertLessThanOrEqual(prepared.data.count, 8 * 1024 * 1024)
    }

    func test_png_with_jpeg_extension_is_never_relabelled() throws {
        guard let image = sampleImage(), let png = encode(image, type: .png) else {
            throw XCTSkip("PNG encoder unavailable")
        }
        let prepared = try AttachmentImagePreparation.prepare(
            data: png, name: "photo.jpg", isImage: true)
        XCTAssertTrue(prepared.name.hasSuffix(".png"))
        XCTAssertEqual(prepared.data, png, "PNG bytes stay PNG and get an honest .png name")
    }

    func test_valid_jpeg_keeps_original_bytes_and_name() throws {
        guard let image = sampleImage(), let jpeg = encode(image, type: .jpeg) else {
            throw XCTSkip("JPEG encoder unavailable")
        }
        let prepared = try AttachmentImagePreparation.prepare(
            data: jpeg, name: "IMG_0002.JPG", isImage: true)
        XCTAssertEqual(prepared.name, "IMG_0002.JPG")
        XCTAssertEqual(prepared.data, jpeg)
    }

    func test_fake_image_bytes_are_refused_not_sent_as_image() {
        XCTAssertThrowsError(try AttachmentImagePreparation.prepare(
            data: Data("not an image".utf8), name: "fake.jpg", isImage: true))
        XCTAssertThrowsError(try AttachmentImagePreparation.prepare(
            data: Data(), name: "empty.jpg", isImage: true))
    }

    func test_oversized_file_refused_and_non_image_passthrough_respects_limit() throws {
        let big = Data(repeating: 0x41, count: 64)
        XCTAssertThrowsError(try AttachmentImagePreparation.prepare(
            data: big, name: "notes.txt", isImage: false, limit: 32))
        let plain = try AttachmentImagePreparation.prepare(
            data: big, name: "notes.txt", isImage: false, limit: 64)
        XCTAssertEqual(plain.name, "notes.txt")
        XCTAssertFalse(plain.isImage)
        XCTAssertEqual(plain.data, big)
    }
}
