import Foundation

/// One connectable service on the Integrations screen (see `docs/INTEGRATIONS.md`).
///
/// `available` is separate from `connected` on purpose: a host with no Composio key can still *show*
/// Gmail, but the button must not look like it will work. `configured` on the state carries the same
/// fact for the whole screen.
/// One connected account for a service. Two Gmails are normal; the label is what the owner recognises.
public struct IntegrationAccount: Identifiable, Codable, Hashable, Sendable {
    public let id: String
    public let label: String
}

public struct IntegrationService: Identifiable, Codable, Hashable, Sendable {
    public let slug: String
    public let name: String
    public let blurb: String
    public let connected: Bool
    public let accountID: String?
    public let available: Bool
    /// Every connected account: empty, one, or several. `connected` is derived from this on the host.
    public let accounts: [IntegrationAccount]
    /// True when this service is connected by a key the owner pastes, not by a hosted sign-in page.
    public let keyBased: Bool

    public var id: String { slug }

    public enum CodingKeys: String, CodingKey {
        case slug, name, blurb, connected, available, accounts, keyBased
        case accountID = "account_id"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        slug = try container.decode(String.self, forKey: .slug)
        name = try container.decode(String.self, forKey: .name)
        blurb = try container.decode(String.self, forKey: .blurb)
        connected = try container.decode(Bool.self, forKey: .connected)
        accountID = try container.decodeIfPresent(String.self, forKey: .accountID)
        available = try container.decodeIfPresent(Bool.self, forKey: .available) ?? true
        accounts = try container.decodeIfPresent([IntegrationAccount].self, forKey: .accounts) ?? []
        // An older host does not send this; absent means "use the browser", not "decode failed".
        keyBased = try container.decodeIfPresent(Bool.self, forKey: .keyBased) ?? false
    }
}

/// One input a key-based service wants, as Composio defines it — never hard-coded in the app.
public struct IntegrationKeyField: Identifiable, Codable, Hashable, Sendable {
    public let name: String
    public let label: String
    public let required: Bool
    public let secret: Bool

    public var id: String { name }
}

public struct IntegrationKeyFields: Codable, Sendable {
    public let slug: String
    public let fields: [IntegrationKeyField]
}

/// One integration key — Composio's project key or a Tailscale API key — as the host reports it.
///
/// There is deliberately no field that can hold the key. `mask` is `••••` plus the last four
/// characters (and only for a key of 12 or more), `source` names the layer in force (`stored` when
/// it was typed into an app, `environment`, `env-file`, `legacy-file`, or `none`), and `configured`
/// is whether any layer has a key at all. `path` is where a key saved from an app is written.
public struct IntegrationKeyState: Codable, Sendable, Equatable {
    public let name: String
    public let label: String
    /// What the key will be used for, in the host's own sentence — the card prints it.
    public let purpose: String
    public let configured: Bool
    public let mask: String?
    public let source: String
    public let path: String
    /// `DELETE` answers whether the file was there; every other verb omits it.
    public let removed: Bool?

    public init(name: String, label: String, purpose: String, configured: Bool,
                mask: String?, source: String, path: String, removed: Bool? = nil) {
        self.name = name
        self.label = label
        self.purpose = purpose
        self.configured = configured
        self.mask = mask
        self.source = source
        self.path = path
        self.removed = removed
    }

    public static func from(_ data: Data) throws -> IntegrationKeyState {
        try JSONDecoder().decode(IntegrationKeyState.self, from: data)
    }

    /// How the card says where a configured key came from, in a person's words.
    public var sourceSentence: String {
        switch source {
        case "stored": return "Saved from this app"
        case "environment": return "From the host's environment"
        case "env-file": return "From the host's .env"
        case "legacy-file": return "From the old key file"
        default: return "Not set"
        }
    }
}

/// `GET /v1/integrations` — what the screen renders, and whether this host can connect anything at all.
public struct IntegrationsState: Codable, Sendable {
    public let configured: Bool
    public let user: String
    public let services: [IntegrationService]

    public static func from(_ data: Data) throws -> IntegrationsState {
        try JSONDecoder().decode(IntegrationsState.self, from: data)
    }
}
