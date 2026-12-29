import Foundation

// MARK: - Models

/// One bot in a group chat's roster.
public struct RoomMemberSummary: Identifiable, Hashable, Codable, Sendable {
    public let profile: String
    public let handle: String
    public let displayName: String

    public init(profile: String, handle: String, displayName: String) {
        self.profile = profile
        self.handle = handle
        self.displayName = displayName
    }

    public var id: String { profile }
    /// What the transcript shows beside a reply, and what a mention types.
    public var mention: String { handle.isEmpty ? profile : handle }
}

/// A group chat: a hosted Dunebot room with a frozen roster.
public struct RoomSummary: Identifiable, Hashable, Codable, Sendable {
    public let id: String
    public let name: String
    public let members: [RoomMemberSummary]
    public let updatedAt: Date?
    public let latestSeq: Int?
    /// Who spoke last: `you`, or the bot's profile name. Nil before anyone has said anything.
    public let lastSpeaker: String?
    public let lastFromOwner: Bool
    public let lastText: String?
    public let lastAt: Date?
    /// Actual host capability for file attachments on this room's send route. The direct host's
    /// `/send` endpoint accepts text + event_id only, so absent an explicit host capability the
    /// app must gate attachments instead of pretending they were uploaded.
    public let supportsAttachments: Bool
    /// A disbanded room keeps answering its log (read-only history) but rejects sends.
    public let disbanded: Bool

    public init(id: String, name: String, members: [RoomMemberSummary],
                updatedAt: Date? = nil, latestSeq: Int? = nil,
                lastSpeaker: String? = nil, lastFromOwner: Bool = false,
                lastText: String? = nil, lastAt: Date? = nil,
                supportsAttachments: Bool = false, disbanded: Bool = false) {
        self.id = id
        self.name = name
        self.members = members
        self.updatedAt = updatedAt
        self.latestSeq = latestSeq
        self.lastSpeaker = lastSpeaker
        self.lastFromOwner = lastFromOwner
        self.lastText = lastText
        self.lastAt = lastAt
        self.supportsAttachments = supportsAttachments
        self.disbanded = disbanded
    }

    public func member(for profile: String) -> RoomMemberSummary? {
        members.first { $0.profile == profile }
    }
}

/// One spoken line in a room. Turn markers are filtered out on the host side, so everything the app
/// receives is either the owner or a bot.
public enum RoomActorKind: String, Codable, Sendable {
    case owner
    case bot
    case system
}

public struct RoomMessage: Identifiable, Hashable, Codable, Sendable {
    public let seq: Int
    public let eventID: String
    /// `you`, or the bot's profile name (or the host's system label).
    public let speaker: String
    public let actorKind: RoomActorKind
    public let text: String
    public let at: Date?
    public let inReplyTo: String?
    public let attachments: [RoomAttachmentDescriptor]

    public var isOwner: Bool { actorKind == .owner }
    public var isSystem: Bool { actorKind == .system }
    public var isBot: Bool { actorKind == .bot }

    public init(seq: Int, eventID: String, speaker: String, isOwner: Bool,
                actorKind: RoomActorKind? = nil,
                text: String, at: Date? = nil, inReplyTo: String? = nil,
                attachments: [RoomAttachmentDescriptor] = []) {
        self.seq = seq
        self.eventID = eventID
        self.speaker = speaker
        self.actorKind = actorKind ?? (isOwner ? .owner : .bot)
        self.text = text
        self.at = at
        self.inReplyTo = inReplyTo
        self.attachments = attachments
    }

    public var id: String { eventID.isEmpty ? "seq-\(seq)" : eventID }
}

/// One file travelling with a room message.
///
/// A room's messages are text on the host, so a file cannot travel as a file: the bridge writes it
/// beside its own database and the message carries the absolute path, which is what the member
/// bots open. This type is the wire shape of that bargain.
public struct RoomAttachment: Hashable, Sendable {
    public let id: String
    public let name: String
    public let data: Data
    public let isImage: Bool

    public init(id: String = UUID().uuidString.lowercased(), name: String,
                data: Data, isImage: Bool) {
        self.id = id
        self.name = name
        self.data = data
        self.isImage = isImage
    }
}

/// A page of a room's log, plus the high-water mark to ask from next time.
/// What the host returns for one completed stage upload.
public struct RoomAttachmentDescriptor: Identifiable, Hashable, Codable, Sendable {
    public let id: String
    public let name: String
    public let mediaType: String
    public let byteCount: Int
    public let sha256: String
    public let kind: String

    public init(id: String, name: String, mediaType: String, byteCount: Int,
                sha256: String, kind: String) {
        self.id = id; self.name = name; self.mediaType = mediaType
        self.byteCount = byteCount; self.sha256 = sha256; self.kind = kind
    }
}

public struct RoomUploadReceipt: Hashable, Codable, Sendable {
    public let id: String
    public let uploadID: String
    public let name: String
    public let mediaType: String
    public let byteCount: Int
    public let sha256: String
    public let kind: String
    public let status: String
    public let expiresAt: Date?

    public init(id: String, uploadID: String, name: String, mediaType: String,
                byteCount: Int, sha256: String, kind: String, status: String,
                expiresAt: Date?) {
        self.id = id; self.uploadID = uploadID; self.name = name; self.mediaType = mediaType
        self.byteCount = byteCount; self.sha256 = sha256; self.kind = kind
        self.status = status; self.expiresAt = expiresAt
    }
}

public struct RoomSendMemberStatus: Hashable, Codable, Sendable {
    public let bot: String
    public let status: String
    public let detail: String?

    public init(bot: String, status: String, detail: String? = nil) {
        self.bot = bot; self.status = status; self.detail = detail
    }
}

public struct RoomSendStatus: Hashable, Sendable {
    public let eventID: String
    public let seq: Int
    public let status: String
    public let accepted: Bool
    public let duplicate: Bool
    public let members: [RoomSendMemberStatus]
    public let attachments: [RoomAttachmentDescriptor]
    public var isTerminal: Bool { status == "completed" || status == "partial" || status == "rejected" }

    public init(eventID: String, seq: Int, status: String, accepted: Bool,
                duplicate: Bool, members: [RoomSendMemberStatus],
                attachments: [RoomAttachmentDescriptor]) {
        self.eventID = eventID; self.seq = seq; self.status = status; self.accepted = accepted
        self.duplicate = duplicate; self.members = members; self.attachments = attachments
    }
}

public struct CachedRoomTranscript: Codable, Sendable {
    public static let currentSchema = 1
    public var schema: Int
    public var roomID: String
    public var savedAt: Double
    public var latestSeq: Int
    public var messages: [RoomMessage]

    public init(roomID: String, savedAt: Double, latestSeq: Int,
                messages: [RoomMessage]) {
        self.schema = Self.currentSchema
        self.roomID = roomID
        self.savedAt = savedAt
        self.latestSeq = latestSeq
        self.messages = messages
    }
}

public struct RoomPage: Codable, Sendable {
    public let messages: [RoomMessage]
    public let latestSeq: Int

    public init(messages: [RoomMessage], latestSeq: Int) {
        self.messages = messages
        self.latestSeq = latestSeq
    }
}

/// A persisted/result status for one room submission. `ambiguous` means the host may or may not
/// have appended the event (timeout / dropped reply); it must be reconciled by event id, never
/// resent automatically or matched by text.
public enum RoomDeliveryStatus: String, Codable, Sendable {
    case sending
    case acknowledged
    case responding
    case rejected
    case ambiguous
}

/// Immutable local manifest entry owned by an outbox submission (no bytes in UserDefaults).
public struct RoomOutboxFile: Hashable, Codable, Sendable {
    public let id: String
    public let name: String
    public let mediaType: String
    public let byteCount: Int
    public let sha256: String
    public let isImage: Bool

    public init(id: String, name: String, mediaType: String, byteCount: Int,
                sha256: String, isImage: Bool) {
        self.id = id; self.name = name; self.mediaType = mediaType
        self.byteCount = byteCount; self.sha256 = sha256; self.isImage = isImage
    }
}

public struct RoomOutboxItem: Identifiable, Codable, Equatable, Sendable {
    public var id: String
    public var text: String
    public var createdAt: Date
    public var status: RoomDeliveryStatus
    public var detail: String?
    public var attachmentNames: [String]
    public var attachmentIDs: [String]
    public var attachmentFiles: [RoomOutboxFile]
    public var draftRevision: Int?

    private enum CodingKeys: String, CodingKey {
        case id, text, createdAt, status, detail, attachmentNames, attachmentIDs,
             attachmentFiles, draftRevision
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        text = try c.decode(String.self, forKey: .text)
        createdAt = try c.decode(Date.self, forKey: .createdAt)
        status = try c.decode(RoomDeliveryStatus.self, forKey: .status)
        detail = try c.decodeIfPresent(String.self, forKey: .detail)
        attachmentNames = try c.decodeIfPresent([String].self, forKey: .attachmentNames) ?? []
        attachmentIDs = try c.decodeIfPresent([String].self, forKey: .attachmentIDs) ?? []
        attachmentFiles = try c.decodeIfPresent([RoomOutboxFile].self, forKey: .attachmentFiles) ?? []
        draftRevision = try c.decodeIfPresent(Int.self, forKey: .draftRevision)
    }

    public init(id: String, text: String, createdAt: Date = Date(),
                status: RoomDeliveryStatus = .sending, detail: String? = nil,
                attachmentNames: [String] = [], attachmentIDs: [String] = [],
                attachmentFiles: [RoomOutboxFile] = [],
                draftRevision: Int? = nil) {
        self.id = id
        self.text = text
        self.createdAt = createdAt
        self.status = status
        self.detail = detail
        self.attachmentNames = attachmentNames
        self.attachmentIDs = attachmentIDs
        self.attachmentFiles = attachmentFiles
        self.draftRevision = draftRevision
    }
}

// MARK: - Bridge surface

/// The bridge's room routes (`/v1/rooms…`), defaulted onto the session-pointer store because it is
/// the one object that already knows the bridge endpoint and mints the single-use ticket each HTTP
/// request needs.
public extension HostClientProtocol {
    func rooms() async throws -> [RoomSummary] { [] }
    func createRoom(name: String, members: [String]) async throws -> RoomSummary {
        throw BotAdminUnavailable()
    }
    func roomPage(_ roomID: String, since seq: Int?) async throws -> RoomPage {
        throw BotAdminUnavailable()
    }
    /// Forward delta (`since`), history page (`before`), or newest page (neither). Limit is bounded
    /// by the host to 200; callers drain forward with the delivered cursor instead of trusting a
    /// separate global high-water mark.
    func roomPage(_ roomID: String, since seq: Int?, before: Int?, limit: Int) async throws -> RoomPage {
        try await roomPage(roomID, since: seq)
    }
    func sendRoomMessage(_ roomID: String, text: String) async throws {
        throw BotAdminUnavailable()
    }
    func sendRoomMessage(_ roomID: String, text: String, eventID: String) async throws {
        try await sendRoomMessage(roomID, text: text)
    }
    func sendRoomMessage(_ roomID: String, text: String, attachments: [RoomAttachment]) async throws {
        try await sendRoomMessage(roomID, text: text)
    }
    /// Staged room attachment upload. Default refuses explicitly when the host/client lacks support.
    func uploadRoomAttachment(_ roomID: String, uploadID: String, name: String,
                              mediaType: String, data: Data) async throws -> RoomUploadReceipt {
        throw RoomFailure.unsupportedAttachments
    }
    func deleteRoomAttachment(_ roomID: String, attachmentID: String) async throws {
        throw BotAdminUnavailable()
    }
    func sendRoomMessage(_ roomID: String, text: String, eventID: String,
                         attachmentIDs: [String], asynchronous: Bool) async throws {
        try await sendRoomMessage(roomID, text: text, eventID: eventID)
    }
    func roomSendStatus(_ roomID: String, eventID: String) async throws -> RoomSendStatus {
        throw BotAdminUnavailable()
    }
    func downloadRoomAttachment(_ roomID: String, attachmentID: String) async throws -> Data {
        throw BotAdminUnavailable()
    }
    func disbandRoom(_ roomID: String) async throws {}
    func renameRoom(_ roomID: String, name: String) async throws {}
}

extension HostHTTPClient {
    /// `GET /v1/rooms`.
    public func rooms() async throws -> [RoomSummary] {
        let data = try await bridgeGET("v1/rooms")
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["rooms"] as? [[String: Any]] else {
            throw RoomFailure.unreadable
        }
        var result: [RoomSummary] = []
        for row in rows {
            guard let room = Self.room(from: row) else { throw RoomFailure.unreadable }
            result.append(room)
        }
        return result
    }

    /// `POST /v1/rooms` — a name plus the bot profiles that join it.
    public func createRoom(name: String, members: [String]) async throws -> RoomSummary {
        let data = try await bridgePOST("v1/rooms",
                                        body: ["name": name, "members": members.map { ["profile": $0] }])
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let room = object["room"] as? [String: Any],
              let summary = Self.room(from: room) else {
            throw RoomFailure.unreadable
        }
        return summary
    }

    /// `GET /v1/rooms/{id}/log?since_seq=` — the delta after `seq`, or the whole thread.
    public func roomPage(_ roomID: String, since seq: Int?) async throws -> RoomPage {
        try await roomPage(roomID, since: seq, before: nil, limit: 200)
    }

    public func roomPage(_ roomID: String, since seq: Int?, before: Int?, limit: Int) async throws -> RoomPage {
        var path = "v1/rooms/\(roomID)/log"
        var query: [String] = []
        if let seq { query.append("since_seq=\(seq)") }
        if let before { query.append("before=\(before)") }
        if limit > 0 { query.append("limit=\(min(limit, 200))") }
        if !query.isEmpty { path += "?" + query.joined(separator: "&") }
        let data = try await bridgeGET(path)
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["events"] as? [[String: Any]],
              let latest = object["latest_seq"] as? Int else {
            throw RoomFailure.unreadable
        }
        var messages: [RoomMessage] = []
        for row in rows {
            guard let message = Self.message(from: row) else { throw RoomFailure.unreadable }
            messages.append(message)
        }
        return RoomPage(messages: messages, latestSeq: latest)
    }

    /// `POST /v1/rooms/{id}/send` — one message; the bots it names are the ones that answer.
    public func sendRoomMessage(_ roomID: String, text: String) async throws {
        try await sendRoomMessage(roomID, text: text, eventID: "")
    }

    public func sendRoomMessage(_ roomID: String, text: String, eventID: String) async throws {
        try await sendRoomMessage(roomID, text: text, eventID: eventID,
                                  attachmentIDs: [], asynchronous: true)
    }

    public func sendRoomMessage(_ roomID: String, text: String, eventID: String,
                                attachmentIDs: [String], asynchronous: Bool) async throws {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty || !attachmentIDs.isEmpty else { throw RoomFailure.emptyText }
        var body: [String: Any] = ["text": trimmed]
        if !eventID.isEmpty {
            body["event_id"] = eventID
            body["async"] = asynchronous
        }
        if !attachmentIDs.isEmpty { body["attachment_ids"] = attachmentIDs }
        _ = try await bridgePOST("v1/rooms/\(roomID)/send", body: body, timeout: 120)
    }

    public func sendRoomMessage(_ roomID: String, text: String,
                                attachments: [RoomAttachment]) async throws {
        guard attachments.isEmpty else {
            // Actual upload first, then text+attachment_ids. Kept as a synchronous convenience for
            // legacy callers that hand bytes directly.
            if let legacy = attachments.first, attachments.count == 1 {
                let eventID = "ios-\(UUID().uuidString.lowercased())"
                let receipt = try await uploadRoomAttachment(roomID, uploadID: "\(eventID)-0",
                                                             name: legacy.name,
                                                             mediaType: legacy.isImage ? "image/jpeg" : "application/octet-stream",
                                                             data: legacy.data)
                try await sendRoomMessage(roomID, text: text, eventID: eventID,
                                          attachmentIDs: [receipt.id], asynchronous: true)
                return
            }
            throw RoomFailure.unsupportedAttachments
        }
        try await sendRoomMessage(roomID, text: text, eventID: "", attachmentIDs: [], asynchronous: true)
    }

    public func uploadRoomAttachment(_ roomID: String, uploadID: String, name: String,
                                     mediaType: String, data: Data) async throws -> RoomUploadReceipt {
        guard data.count <= 8 * 1024 * 1024 else {
            throw RoomFailure.uploadTooLarge
        }
        guard let encName = name.addingPercentEncoding(withAllowedCharacters: .alphanumerics),
              let encID = uploadID.addingPercentEncoding(withAllowedCharacters: .alphanumerics) else {
            throw RoomFailure.unreadable
        }
        let encodedName = name.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? encName
        let dataOut = try await bridgeSendWithHeaders(
            "v1/rooms/\(roomID)/attachments", method: "POST", body: data,
            contentType: mediaType,
            headers: ["x-dune-filename": encodedName, "x-dune-upload-id": encID,
                      "x-dune-media-type": mediaType],
            timeout: 120)
        guard let object = try? JSONSerialization.jsonObject(with: dataOut) as? [String: Any],
              let receipt = object["attachment"] as? [String: Any],
              let id = receipt["id"] as? String, let nameOut = receipt["name"] as? String,
              let media = receipt["media_type"] as? String,
              let size = receipt["byte_count"] as? Int,
              let sha = receipt["sha256"] as? String,
              let kind = receipt["kind"] as? String,
              let status = receipt["status"] as? String else { throw RoomFailure.unreadable }
        return RoomUploadReceipt(id: id, uploadID: uploadID, name: nameOut, mediaType: media,
                                 byteCount: size, sha256: sha, kind: kind, status: status,
                                 expiresAt: (receipt["expires_at"] as? Double).map { Date(timeIntervalSince1970: $0) })
    }

    public func deleteRoomAttachment(_ roomID: String, attachmentID: String) async throws {
        _ = try await bridgeDELETE("v1/rooms/\(roomID)/attachments/\(attachmentID)")
    }

    public func roomSendStatus(_ roomID: String, eventID: String) async throws -> RoomSendStatus {
        let data = try await bridgeGET("v1/rooms/\(roomID)/sends/\(eventID)")
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let eid = object["event_id"] as? String,
              let seq = object["seq"] as? Int,
              let status = object["status"] as? String else { throw RoomFailure.unreadable }
        let members: [RoomSendMemberStatus] = (object["members"] as? [[String: Any]] ?? []).compactMap { row in
            guard let bot = row["bot"] as? String, let state = row["status"] as? String else { return nil }
            return RoomSendMemberStatus(bot: bot, status: state, detail: row["detail"] as? String)
        }
        let attachments = (object["attachments"] as? [[String: Any]] ?? []).compactMap(Self.attachmentDescriptor)
        return RoomSendStatus(eventID: eid, seq: seq, status: status,
                              accepted: object["accepted"] as? Bool ?? true,
                              duplicate: object["duplicate"] as? Bool ?? false,
                              members: members, attachments: attachments)
    }

    public func downloadRoomAttachment(_ roomID: String, attachmentID: String) async throws -> Data {
        try await bridgeGET("v1/rooms/\(roomID)/attachments/\(attachmentID)", timeout: 120)
    }

    /// `POST /v1/rooms/{id}/rename` — the host's own verb (`groups.rename`), so the name lives
    /// where the room lives: every device and every member's view agree, and the rename event is
    /// part of the room's log.
    ///
    /// This has to be declared on the *concrete* store. The protocol's default is a no-op
    /// (`func renameRoom(…) async throws {}` in `public extension HostClientProtocol`), so a
    /// store that merely forgets this one inherits "succeed and do nothing": the app renames
    /// locally, re-reads the list from the host, and shows the old name with no error anywhere.
    public func renameRoom(_ roomID: String, name: String) async throws {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        _ = try await bridgePOST("v1/rooms/\(roomID)/rename", body: ["name": trimmed])
    }

    /// `POST /v1/rooms/{id}/disband` — remove the room for good. Same trap as the rename: the
    /// protocol default returns without a request, so deleting a group chat would look like it
    /// worked until the next list reload brought it back.
    public func disbandRoom(_ roomID: String) async throws {
        _ = try await bridgePOST("v1/rooms/\(roomID)/disband", body: [:])
    }

    // MARK: Decoding

    private static func room(from row: [String: Any]) -> RoomSummary? {
        guard let id = row["room_id"] as? String, !id.isEmpty else { return nil }
        let members = (row["members"] as? [[String: Any]] ?? []).compactMap { member -> RoomMemberSummary? in
            guard let profile = member["profile"] as? String else { return nil }
            return RoomMemberSummary(profile: profile,
                                     handle: member["handle"] as? String ?? profile,
                                     displayName: member["display_name"] as? String ?? profile)
        }
        let updated = (row["updated_at"] as? Double).map { Date(timeIntervalSince1970: $0) }
        let lastAt = (row["last_at"] as? Double).map { Date(timeIntervalSince1970: $0) }
        let capabilities = row["capabilities"] as? [String: Any]
        let supportsAttachments = (capabilities?["room_attachments_v1"] as? Bool)
            ?? (row["supports_attachments"] as? Bool)
            ?? (capabilities?["attachments"] as? Bool)
            ?? false
        let disbanded = (row["disbanded_at"] != nil) && !(row["disbanded_at"] is NSNull)
        return RoomSummary(id: id,
                           name: row["name"] as? String ?? id,
                           members: members,
                           updatedAt: updated,
                           latestSeq: row["latest_seq"] as? Int,
                           lastSpeaker: row["last_speaker"] as? String,
                           lastFromOwner: row["last_from_owner"] as? Bool ?? false,
                           lastText: row["last_text"] as? String,
                           lastAt: lastAt,
                           supportsAttachments: supportsAttachments,
                           disbanded: disbanded)
    }

    private static func message(from row: [String: Any]) -> RoomMessage? {
        guard let seq = row["seq"] as? Int,
              let text = row["text"] as? String,
              let actor = row["actor"] as? [String: Any],
              let kind = actor["kind"] as? String,
              let eventID = row["event_id"] as? String, !eventID.isEmpty else { return nil }
        let label = actor["label"] as? String ?? actor["profile"] as? String
            ?? (kind == "user" ? "you" : kind == "system" ? "System" : "bot")
        let actorKind: RoomActorKind
        switch kind {
        case "user": actorKind = .owner
        case "system": actorKind = .system
        default: actorKind = .bot
        }
        let at = (row["at"] as? Double).map { Date(timeIntervalSince1970: $0) }
        let attachments = (row["attachments"] as? [[String: Any]] ?? []).compactMap(attachmentDescriptor)
        return RoomMessage(seq: seq,
                           eventID: eventID,
                           speaker: label,
                           isOwner: actorKind == .owner,
                           actorKind: actorKind,
                           text: text,
                           at: at,
                           inReplyTo: row["in_reply_to"] as? String,
                           attachments: attachments)
    }

    static func attachmentDescriptor(_ row: [String: Any]) -> RoomAttachmentDescriptor? {
        guard let id = row["id"] as? String, let name = row["name"] as? String,
              let media = row["media_type"] as? String,
              let size = row["byte_count"] as? Int,
              let sha = row["sha256"] as? String,
              let kind = row["kind"] as? String else { return nil }
        return RoomAttachmentDescriptor(id: id, name: name, mediaType: media,
                                        byteCount: size, sha256: sha, kind: kind)
    }
}

public enum RoomFailure: LocalizedError {
    case unreadable
    case emptyText
    case unsupportedAttachments
    case uploadTooLarge
    case scopeChanged

    public var errorDescription: String? {
        switch self {
        case .unreadable: return "The host answered with something this app could not read."
        case .emptyText: return "This host needs text in a group message."
        case .unsupportedAttachments:
            return "This host's group chats accept text only right now; files were not sent."
        case .uploadTooLarge:
            return "That file is larger than the 8 MB group attachment limit."
        case .scopeChanged:
            return "The host changed before this action finished; try again."
        }
    }
}

/// How a failed room send must be treated. A definite rejection may be retried or dismissed; an
/// ambiguous timeout may have appended the event and must only be reconciled by its event id.
public enum RoomDeliveryClass: Equatable, Sendable {
    case rejected
    case ambiguous

    public static func classify(_ error: Error) -> RoomDeliveryClass {
        if let failure = error as? RoomFailure {
            switch failure {
            case .unsupportedAttachments, .emptyText, .uploadTooLarge: return .rejected
            default: return .ambiguous
            }
        }
        if let failure = error as? HostHTTPClient.Failure, case let .rejected(status, _) = failure {
            return (400..<500).contains(status) ? .rejected : .ambiguous
        }
        if let url = error as? URLError {
            switch url.code {
            case .timedOut, .networkConnectionLost, .badServerResponse, .cannotParseResponse:
                return .ambiguous
            default:
                return .rejected
            }
        }
        let text = String(describing: error).lowercased()
        if text.contains("refused") || text.contains("rejected") || text.contains("422")
            || text.contains("401") || text.contains("403") {
            return .rejected
        }
        return .ambiguous
    }
}
