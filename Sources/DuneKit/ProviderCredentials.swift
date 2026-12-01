import Foundation

// MARK: - The host's harness logins

/// One provider credential the host holds, **as a mask**.
///
/// There is no field here that could carry the value, by construction: the host's routes answer with
/// a mask and a label and nothing else (`duned/src/harness/credentials.rs`). A model that could hold
/// the key would be the first step toward a copy of it in memory, in a log, or in a crash report —
/// which is exactly what this feature exists to prevent.
public struct ProviderCredential: Sendable, Equatable, Identifiable {
    /// The provider id the CLI knows (`anthropic`, `github-copilot`, …).
    public let provider: String
    /// The owner's own label for this login, when they gave one.
    public let label: String?
    /// `••••` plus the last four characters, or `••••` alone for a short key. Never the key.
    public let mask: String
    /// The `type` the driver's own file records: `api`, `oauth`, …
    public let kind: String
    /// When it was set, when the host recorded one.
    public let updatedAt: Date?

    public var id: String { provider }

    public init(provider: String, label: String? = nil, mask: String, kind: String = "api",
                updatedAt: Date? = nil) {
        self.provider = provider
        self.label = label
        self.mask = mask
        self.kind = kind
        self.updatedAt = updatedAt
    }

    static func decode(_ row: [String: Any]) -> ProviderCredential? {
        guard let provider = (row["provider"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines), !provider.isEmpty
        else { return nil }
        let label = (row["label"] as? String).flatMap { value -> String? in
            let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        }
        var updated: Date?
        if let seconds = (row["updated_at"] as? NSNumber)?.doubleValue, seconds > 0 {
            updated = Date(timeIntervalSince1970: seconds)
        }
        return ProviderCredential(provider: provider,
                                  label: label,
                                  mask: (row["mask"] as? String) ?? "••••",
                                  kind: (row["kind"] as? String) ?? "api",
                                  updatedAt: updated)
    }
}

/// One harness on the host, with whatever logins this host holds for it.
///
/// `supported` is the host's own statement that it knows where this CLI reads a **credential file it
/// can write**. A driver with `supported == false` cannot be given a login from an app at all — and
/// the sheet says so rather than offering a form that would write a file nothing reads. That is not
/// the same as "has nowhere to sign in": `omp` keeps its logins in its own agent directory, so its row
/// carries `lines` (the host's own sentences naming the real paths and the login command) instead of a
/// form. The copy lives in `credentials::auth_lines` on the host, so the Mac, the phone and the web
/// page cannot describe the same driver differently.
public struct ProviderDriver: Sendable, Equatable, Identifiable {
    public let driver: String
    public let displayName: String
    /// The CLI is installed on the host (`PATH`), so a save can be checked immediately.
    public let installed: Bool
    public let supported: Bool
    /// Whether this driver queues a second prompt mid-turn (`Capabilities::session_steer` on the
    /// host). The composer offers **Send as correction** only when this is true, and offers
    /// **Cancel and send** — which works everywhere — when it is false. An older host does not send
    /// the field; absent reads as `false`, the safe answer.
    public let canSteer: Bool
    /// Where the file lives on the host. Not a secret; the operator's next question. For a driver
    /// with no credential file this is the first path it *does* read (`omp`: its `models.yml`).
    public let path: String
    public let credentials: [ProviderCredential]
    /// The host's own sentences about how this harness takes a login — the real paths, whether they
    /// exist, the provider variables and whether they are set, and the command to run. Rendered
    /// verbatim; an app that wrote its own copy would be the fourth place to get it wrong.
    public let lines: [String]

    public var id: String { driver }

    public init(driver: String, displayName: String, installed: Bool, supported: Bool,
                canSteer: Bool = false, path: String = "",
                credentials: [ProviderCredential] = [], lines: [String] = []) {
        self.driver = driver
        self.displayName = displayName
        self.installed = installed
        self.supported = supported
        self.canSteer = canSteer
        self.path = path
        self.credentials = credentials
        self.lines = lines
    }

    static func decode(_ row: [String: Any]) -> ProviderDriver? {
        guard let driver = (row["driver"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines), !driver.isEmpty
        else { return nil }
        let name = (row["displayName"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? driver
        let credentials = (row["providers"] as? [[String: Any]] ?? []).compactMap(
            ProviderCredential.decode)
        // A host that predates this field sends no `lines`; the row then falls back to its own
        // sentence about `supported`, which is still true of it.
        let lines = (row["lines"] as? [String] ?? [])
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return ProviderDriver(driver: driver,
                              displayName: name,
                              installed: (row["installed"] as? Bool) ?? false,
                              supported: (row["supported"] as? Bool) ?? false,
                              canSteer: (row["steer"] as? Bool) ?? false,
                              path: (row["path"] as? String) ?? "",
                              credentials: credentials,
                              lines: lines)
    }
}

/// What the host answered after a write: **stored**, and what the driver made of it.
///
/// `stored` and `configured` are separate facts on purpose. A login can be stored on a host where the
/// CLI is not installed yet, and a stored login can be one the CLI rejects. Collapsing them is how an
/// app tells someone "saved and accepted" about a credential nothing accepted.
public struct ProviderCredentialReport: Sendable, Equatable {
    public let driver: String
    public let provider: String
    public let label: String?
    public let mask: String
    public let stored: Bool
    public let installed: Bool
    /// The CLI accepted it: it started and answered the ACP handshake with this login in place.
    public let configured: Bool
    /// The driver's own words, already scrubbed by the host of anything in the file.
    public let message: String
    public let path: String

    public init(driver: String, provider: String, label: String?, mask: String, stored: Bool,
                installed: Bool, configured: Bool, message: String, path: String = "") {
        self.driver = driver
        self.provider = provider
        self.label = label
        self.mask = mask
        self.stored = stored
        self.installed = installed
        self.configured = configured
        self.message = message
        self.path = path
    }

    /// The one line a save screen shows. The three cases are genuinely different outcomes and the
    /// owner's next action differs for each, so they are three sentences.
    public var headline: String {
        if configured { return "Saved — \(driver) accepted the login" }
        if !installed { return "Saved — \(driver) is not installed on the host yet" }
        return "Saved — but \(driver) did not accept it"
    }

    static func decode(_ object: [String: Any]) -> ProviderCredentialReport? {
        guard let driver = object["driver"] as? String,
              let provider = object["provider"] as? String
        else { return nil }
        return ProviderCredentialReport(
            driver: driver,
            provider: provider,
            label: (object["label"] as? String).flatMap { $0.isEmpty ? nil : $0 },
            mask: (object["mask"] as? String) ?? "••••",
            stored: (object["stored"] as? Bool) ?? true,
            installed: (object["installed"] as? Bool) ?? false,
            configured: (object["configured"] as? Bool) ?? false,
            message: (object["message"] as? String) ?? "",
            path: (object["path"] as? String) ?? "")
    }
}

/// The provider ids the sheet offers beside "other". Not an allowlist — the text field takes any
/// slug, because `opencode` supports providers this build has never heard of.
///
/// `opencode-go` is one of them: it is a real provider id `opencode auth login` writes into
/// `auth.json`, and a picker that only offered the ten original ids left an owner who uses it with
/// nothing to select. The list is a convenience, never a gate — the daemon stores whatever slug the
/// driver accepts and never checks membership.
public enum ProviderCatalog {
    public static let common: [String] = [
        "anthropic", "openai", "google", "github-copilot", "openrouter",
        "xai", "deepseek", "groq", "mistral", "azure", "opencode-go",
    ]

    /// The id a save will use: what the owner typed if they typed anything, otherwise the picker's
    /// choice. One rule, both sheets, so a typed `opencode-go` is never quietly replaced by
    /// `anthropic` — the mistake this function exists to make impossible.
    public static func chosen(picked: String, typed: String) -> String {
        let other = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        return other.isEmpty ? picked : other
    }
}
