import DuneKit
import Foundation

/// Encodes the byte-only subset of the host's attachment upload. The caller posts it to
/// `POST /v1/bots/{bot}/attachments` over the device's access token, and gets an
/// `@image:`/`@file:` reference back.
struct AttachmentPayload {
    /// One source of truth for the client-side ceiling: `AttachmentBudget.maximumBytes`
    /// (8 MiB, the daemon's `MAX_ATTACHMENT_BYTES`). `DuneAppKit.AppModel.maxAttachmentBytes`
    /// mirrors the same number; it is a separate literal only because that module cannot import
    /// the app's sources.
    static let maximumBytes = AttachmentBudget.maximumBytes
    let name: String
    let data: Data
    let isImage: Bool

    enum Failure: LocalizedError {
        case empty, tooLarge
        var errorDescription: String? {
            switch self {
            case .empty:
                return AttachmentBudgetError.empty.errorDescription
            case .tooLarge:
                return AttachmentBudgetError.tooLarge(byteCount: 0,
                                                      maximumBytes: AttachmentBudget.maximumBytes).errorDescription
            }
        }
    }
}
