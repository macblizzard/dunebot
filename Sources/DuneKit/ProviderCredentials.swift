import Foundation

// MARK: - The host's harnesses, and the login each one holds

/// How far a harness's login has got on the host.
///
/// Three words, and they are the whole of what an app may say about a login: **none** — there is no
/// credential here; **pending** — the harness is waiting for the owner (a browser page, a code to
/// paste, a device to approve); **ready** — the harness holds a login it can use.
///
/// `pending` is why this is an enum and not a `Bool`: a boolean cannot describe a flow that has
/// started and not finished, and collapsing it into "not signed in" made the Codex row look like
/// nothing had happened after the owner had already been sent to ChatGPT.
public enum HarnessLoginState: String, Sendable, Equatable {
    case none
    case pending
    case ready

    /// An unknown word from a newer host reads as `none` — the safe direction: the row offers
    /// **Sign in** instead of claiming a login this app cannot describe.
    static func decode(_ value: Any?) -> HarnessLoginState {
        guard let raw = value as? String else { return .none }
        return HarnessLoginState(rawValue: raw.lowercased()) ?? .none
    }
}

/// What kind of sign-in a harness takes, as the host names it.
///
/// * **chatgpt** — the harness signs in with a ChatGPT account; the host hands back a URL and a code
///   to enter there, and the login finishes on its own (`codex login`).
/// * **provider-picker** — the harness takes an API key for one of the providers it knows
///   (`opencode`, `omp`); the app picks a provider and writes a key for it.
/// * **config-file** — the harness reads a config file this build cannot write, so there is no
///   login an app can give it and the row says so instead of offering a form.
public enum HarnessLoginSetupKind: String, Sendable, Equatable {
    case chatgpt
    case providerPicker = "provider-picker"
    case configFile = "config-file"

    /// A kind this build has not been taught reads as `configFile`: the pane explains that the
    /// harness is configured outside the app rather than drawing a form that would write nothing.
    static func decode(_ value: Any?) -> HarnessLoginSetupKind {
        guard let raw = value as? String else { return .configFile }
        return HarnessLoginSetupKind(rawValue: raw.lowercased()) ?? .configFile
    }
}

/// One provider a picker harness can be given a key for — `id`, the name it prints, and whether the
/// host already holds a key for it.
///
/// There is deliberately no field for the key and none for its mask: this is the *inventory*, and
/// the only value this app ever sees comes back from a write, as a mask, for the one provider it
/// just wrote.
public struct HarnessProviderChoice: Sendable, Equatable, Identifiable {
    public let id: String
    public let label: String
    public let hasKey: Bool

    public init(id: String, label: String? = nil, hasKey: Bool = false) {
        self.id = id
        self.label = (label?.isEmpty == false ? label : nil) ?? id
        self.hasKey = hasKey
    }

    static func decode(_ row: [String: Any]) -> HarnessProviderChoice? {
        guard let id = (row["id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !id.isEmpty
        else { return nil }
        return HarnessProviderChoice(id: id,
                                     label: row["label"] as? String,
                                     hasKey: (row["has_key"] as? Bool) ?? false)
    }
}

/// The static half of a harness's sign-in: what kind it is, where to go, and — for a picker — the
/// providers it can be given a key for.
public struct HarnessLoginSetup: Sendable, Equatable {
    public let kind: HarnessLoginSetupKind
    /// Where the owner goes to approve a `chatgpt` login. Nil for a picker.
    public let url: String?
    /// The code to enter on that page, when the host prints one.
    public let code: String?
    /// The host's own sentence about the flow, shown under the URL.
    public let instructions: String?
    /// A picker's providers, in the host's order. Empty for every other kind.
    public let providers: [HarnessProviderChoice]

    public init(kind: HarnessLoginSetupKind, url: String? = nil, code: String? = nil,
                instructions: String? = nil, providers: [HarnessProviderChoice] = []) {
        self.kind = kind
        self.url = url.flatMap { $0.isEmpty ? nil : $0 }
        self.code = code.flatMap { $0.isEmpty ? nil : $0 }
        self.instructions = instructions.flatMap { $0.isEmpty ? nil : $0 }
        self.providers = providers
    }

    /// Whether the owner picks a provider and types a key, rather than approving on a web page.
    public var isPicker: Bool { kind == .providerPicker }

    /// Whether an app can give this harness a login at all. `config-file` is the one kind it cannot.
    public var takesAppLogin: Bool { kind != .configFile }

    static func decode(_ row: [String: Any]) -> HarnessLoginSetup {
        let providers = (row["providers"] as? [[String: Any]] ?? [])
            .compactMap(HarnessProviderChoice.decode)
        return HarnessLoginSetup(kind: HarnessLoginSetupKind.decode(row["kind"]),
                                 url: row["url"] as? String,
                                 code: row["code"] as? String,
                                 instructions: row["instructions"] as? String,
                                 providers: providers)
    }
}

/// One harness's login as the host reports it: the state, the account it belongs to, and the setup
/// that says how to sign in.
public struct HarnessLogin: Sendable, Equatable {
    public let state: HarnessLoginState
    /// Who the login belongs to — `you@example.com`, a plan name — when the host knows. Never a key.
    public let account: String?
    public let setup: HarnessLoginSetup?

    public init(state: HarnessLoginState, account: String? = nil, setup: HarnessLoginSetup? = nil) {
        self.state = state
        self.account = account.flatMap { $0.isEmpty ? nil : $0 }
        self.setup = setup
    }

    /// The one word a row prints for the state, with the account beside it when there is one.
    ///
    /// Three states, three sentences — and `pending` says *waiting for you*, because that is the
    /// only one where the owner has something to do.
    public var summary: String {
        switch state {
        case .ready:
            if let account { return "Signed in as \(account)" }
            return "Signed in"
        case .pending:
            return "Waiting for you"
        case .none:
            return "Not signed in"
        }
    }

    public var isReady: Bool { state == .ready }
    public var isPending: Bool { state == .pending }
    public var isPicker: Bool { setup?.isPicker ?? false }
    public var takesAppLogin: Bool { setup?.takesAppLogin ?? true }

    static func decode(_ row: [String: Any]) -> HarnessLogin {
        HarnessLogin(state: HarnessLoginState.decode(row["state"]),
                     account: row["account"] as? String,
                     setup: (row["setup"] as? [String: Any]).map(HarnessLoginSetup.decode))
    }
}

/// One provider credential the host holds, **as a mask**.
///
/// Kept for the hosts that answered the old `/v1/harness/providers` shape (a `providers` array of
/// `{provider, label, mask}` per driver). The current shape reports a login's *state* instead, and a
/// mask only when a write answers one — but an app talking to the older host still needs these rows
/// to say "there is a login here" without ever holding the value.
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

/// One harness on the host: `GET /v1/providers` answers three of these — `opencode`, `omp`, `codex`.
///
/// The fields are the host's: `id` (the driver id every route takes), `label` (what the row prints),
/// `installed` (the CLI is on the host's `PATH`, so signing in can be checked immediately),
/// `version` and `transport` (what the harness says about itself), and `login` — the state, the
/// account and the setup that says how to sign in.
///
/// `driver` and `displayName` still exist because they are what every other surface in this app
/// calls the same two facts; they are the `id` and the `label`, not a second reading of the wire.
///
/// `supported` is the host's own statement that it knows where this CLI reads a **credential file it
/// can write**. A driver with `supported == false` cannot be given a login from an app at all — and
/// the sheet says so rather than offering a form that would write a file nothing reads. That is not
/// the same as "has nowhere to sign in": `omp` keeps its logins in its own agent directory, so its row
/// carries `lines` (the host's own sentences naming the real paths and the login command). The copy
/// lives in `credentials::auth_lines` on the host, so the Mac, the phone and the web page cannot
/// describe the same driver differently.
public struct ProviderDriver: Sendable, Equatable, Identifiable {
    public let driver: String
    public let displayName: String
    /// The CLI is installed on the host (`PATH`), so a save can be checked immediately.
    public let installed: Bool
    /// Whether this driver can be given a login from an app at all. `false` is a harness that reads
    /// a config file this build cannot write; the row says so rather than offering a form.
    public let supported: Bool
    /// Whether this driver queues a second prompt mid-turn (`Capabilities::session_steer` on the
    /// host). A message sent while a turn runs is a **correction** and goes in without a choice on a
    /// driver where this is true; a driver where it is false gets the fallback bar — **Cancel and
    /// send**, which works everywhere, or **Send after**. An older host does not send the field;
    /// absent reads as `false`, so the fallback is what is offered.
    public let canSteer: Bool
    /// Where the file lives on the host. Not a secret; the operator's next question. For a driver
    /// with no credential file this is the first path it *does* read (`omp`: its `models.yml`).
    public let path: String
    /// The login this harness holds, or the one it is waiting for.
    public let login: HarnessLogin
    /// The harness's own version string, when it printed one.
    public let version: String?
    /// How the harness is reached — `acp` today. Printed in the pane's second line.
    public let transport: String?
    /// Logins from the older host shape, as masks. Empty against a host that answers `login`.
    public let credentials: [ProviderCredential]
    /// The host's own sentences about how this harness takes a login — the real paths, whether they
    /// exist, the provider variables and whether they are set, and the command to run. Rendered
    /// verbatim; an app that wrote its own copy would be the fourth place to get it wrong.
    public let lines: [String]

    public var id: String { driver }

    public init(driver: String, displayName: String? = nil, installed: Bool, supported: Bool,
                canSteer: Bool = false, path: String = "",
                login: HarnessLogin = HarnessLogin(state: .none),
                version: String? = nil, transport: String? = nil,
                credentials: [ProviderCredential] = [], lines: [String] = []) {
        self.driver = driver
        self.displayName = displayName.flatMap { $0.isEmpty ? nil : $0 } ?? driver
        self.installed = installed
        self.supported = supported
        self.canSteer = canSteer
        self.path = path
        self.login = login
        self.version = version.flatMap { $0.isEmpty ? nil : $0 }
        self.transport = transport.flatMap { $0.isEmpty ? nil : $0 }
        self.credentials = credentials
        self.lines = lines
    }

    /// Whether the host says this harness holds a login — by state, or by an older host's mask.
    public var hasLogin: Bool { login.isReady || !credentials.isEmpty }

    /// The provider ids an older host reported a login for, in its order.
    public var legacyProviders: [String] { credentials.map(\.provider) }

    static func decode(_ row: [String: Any]) -> ProviderDriver? {
        // `id` is the current field; `driver` is the one the first shape answered, and either is
        // the id every route takes.
        guard let driver = ((row["id"] as? String) ?? (row["driver"] as? String))?
            .trimmingCharacters(in: .whitespacesAndNewlines), !driver.isEmpty
        else { return nil }
        let label = (row["label"] as? String) ?? (row["displayName"] as? String)
        let credentials = (row["providers"] as? [[String: Any]] ?? []).compactMap(
            ProviderCredential.decode)
        // No `login` object is the older host: its masks are the only evidence of a login, and a
        // driver that reported `supported` took a credential then. Nothing is invented about *how*
        // to sign in — `setup` stays nil, so the pane offers the field it always offered.
        let login: HarnessLogin
        if let object = row["login"] as? [String: Any] {
            login = HarnessLogin.decode(object)
        } else {
            login = HarnessLogin(state: credentials.isEmpty ? .none : .ready)
        }
        // The host's word when it sends one. When it does not, the login's own setup is the next
        // best evidence (`config-file` is a harness this build cannot write, everything else it
        // can). With neither — an older host that never said — the answer is `false`: an app does
        // not offer a form that would write a file nothing reads.
        let supported = (row["supported"] as? Bool) ?? (login.setup?.takesAppLogin ?? false)
        // A host that predates this field sends no `lines`; the row then falls back to its own
        // sentence about `supported`, which is still true of it.
        let lines = (row["lines"] as? [String] ?? [])
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return ProviderDriver(driver: driver,
                              displayName: label,
                              installed: (row["installed"] as? Bool) ?? false,
                              supported: supported,
                              canSteer: (row["steer"] as? Bool) ?? false,
                              path: (row["path"] as? String) ?? "",
                              login: login,
                              version: row["version"] as? String,
                              transport: row["transport"] as? String,
                              credentials: credentials,
                              lines: lines)
    }
}

/// The answer to `POST /v1/providers/:id/login` (`202`): the handle to poll, and where the owner
/// goes.
///
/// `loginID` is what `GET /v1/providers/:id/login/:login_id` takes; the URL and code are for the
/// person, and the code is the host's, not a secret of this app's.
public struct HarnessLoginTicket: Sendable, Equatable {
    public let loginID: String
    public let url: String?
    public let code: String?
    public let instructions: String?

    public init(loginID: String, url: String? = nil, code: String? = nil,
                instructions: String? = nil) {
        self.loginID = loginID
        self.url = url.flatMap { $0.isEmpty ? nil : $0 }
        self.code = code.flatMap { $0.isEmpty ? nil : $0 }
        self.instructions = instructions.flatMap { $0.isEmpty ? nil : $0 }
    }

    static func decode(_ object: [String: Any]) -> HarnessLoginTicket? {
        guard let id = (object["login_id"] as? String) ?? (object["id"] as? String),
              !id.isEmpty
        else { return nil }
        return HarnessLoginTicket(loginID: id,
                                  url: object["url"] as? String,
                                  code: object["code"] as? String,
                                  instructions: object["instructions"] as? String)
    }
}

/// The answer to `GET /v1/providers/:id/login/:login_id`: how the flow is going, and the host's own
/// sentence when it is not going well (`detail`).
public struct HarnessLoginStatus: Sendable, Equatable {
    public let state: HarnessLoginState
    public let account: String?
    public let detail: String?

    public init(state: HarnessLoginState, account: String? = nil, detail: String? = nil) {
        self.state = state
        self.account = account.flatMap { $0.isEmpty ? nil : $0 }
        self.detail = detail.flatMap { $0.isEmpty ? nil : $0 }
    }

    public var isReady: Bool { state == .ready }
    public var isPending: Bool { state == .pending }

    static func decode(_ object: [String: Any]) -> HarnessLoginStatus {
        HarnessLoginStatus(state: HarnessLoginState.decode(object["state"]),
                           account: object["account"] as? String,
                           detail: object["detail"] as? String)
    }
}

/// The answer to `PUT /v1/providers/:id/providers/:provider`: the provider that was written and the
/// mask the host keeps for it.
///
/// The mask is the *only* form of the key that reaches this app, and it is echoed back exactly as
/// the host wrote it — this app never composes one.
public struct HarnessProviderWrite: Sendable, Equatable {
    public let provider: String
    public let mask: String

    public init(provider: String, mask: String) {
        self.provider = provider
        self.mask = mask
    }

    static func decode(_ object: [String: Any]) -> HarnessProviderWrite? {
        let provider = (object["provider"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !provider.isEmpty else { return nil }
        return HarnessProviderWrite(provider: provider,
                                    mask: (object["mask"] as? String) ?? "")
    }
}

/// The three harnesses this build knows, and the sign-in each one takes.
///
/// The host is the authority: a driver's own `login.setup.kind` is what a sheet draws, and this table
/// is used **only** when a host answers a driver with no `login` object at all (an older build), or
/// for a driver the host lists without a setup. Then the sheet still knows that `codex` signs in with
/// ChatGPT and that `opencode`/`omp` take a provider and a key, instead of drawing a key field for a
/// login that has no key.
///
/// It is not an allowlist: a host with a fourth harness draws whatever that harness's setup says, and
/// one it says nothing about gets the config-file sentence rather than a guess.
public enum HarnessContract {
    public static let known: [(id: String, label: String, kind: HarnessLoginSetupKind)] = [
        ("opencode", "OpenCode", .providerPicker),
        ("omp", "OhMyPi", .providerPicker),
        ("codex", "Codex", .chatgpt),
    ]

    /// What this build expects of one driver, when the host did not say.
    public static func kind(for driver: String) -> HarnessLoginSetupKind? {
        let id = driver.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return known.first { $0.id == id }?.kind
    }

    /// The name a row prints for one of the three, when the host sent no label.
    public static func label(for driver: String) -> String? {
        let id = driver.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return known.first { $0.id == id }?.label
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
