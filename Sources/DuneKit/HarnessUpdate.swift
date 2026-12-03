import Foundation

// MARK: - The board

/// One row of `GET /v1/harness`: a driver this host can run, the version its binary printed, and
/// how that version stands against the pin the image was built with.
///
/// **Nothing here is guessed.** `updateAvailable` is `nil` when the image published no pin — the
/// host's own way of saying *unknown*, which is not *up to date* — and a driver that cannot be
/// updated says so through `updatable` and `packages`, so a pane draws a sentence instead of a
/// button the host would refuse. The host is the only authority for both, because only it can ask
/// the binary what it is (`duned/src/harness/update.rs`).
public struct HostHarness: Sendable, Equatable, Identifiable {
    /// The driver id every route takes (`opencode`, `omp`, `codex`, `dsh`).
    public let id: String
    public let displayName: String
    /// Whether the binary exists **and answered `--version`**. A `PATH` hit that cannot say what it
    /// is does not count, on the host or here.
    public let installed: Bool
    /// What the binary printed, verbatim — the line a person recognises, tool name and all.
    public let version: String?
    /// The number inside `version`, normalised by the host (`opencode v2.4.3` → `2.4.3`). A pane
    /// prints a `v` before this and never before the raw line, so a row cannot read
    /// `vopencode v2.4.3`.
    public let versionNumber: String?
    /// How the version was asked for. Every driver answers `--version` today; the field stays so a
    /// pane never has to assume it.
    public let versionSource: String
    /// The pin the image was built with, from `DUNEBOT_HARNESS_<ID>_VERSION`.
    public let builtVersion: String?
    /// The newest version the vendor publishes, learned by the host and kept for half an hour.
    /// `nil` is **unknown** — the lookup failed or has not happened yet — never "the same as
    /// installed". A row with a nil here still compares against the image's pin.
    public let upstreamVersion: String?
    /// The host's own word for the comparison: `in-step`, `behind-image`, `behind-upstream`,
    /// `ahead-of-image`, `differs` or `unknown`.
    public let relation: String
    /// The host's answer to "is a newer version available": true when the binary is older than the
    /// image's pin **or** the vendor's newest release. `nil` is an older host that did not answer,
    /// and is never drawn as "up to date".
    public let updateAvailable: Bool?
    /// Whether this host can install a newer version at all: the driver is an npm package.
    public let updatable: Bool
    /// Where the installed binary is. A path, not a secret.
    public let installPath: String?
    /// The npm package names an update would install, empty for a driver the image bakes.
    public let packages: [String]
    /// The host's own sentence for a row that has no Update button but is behind the image: where
    /// the driver comes from, and why only a newer image moves it. `nil` when there is nothing to
    /// explain — in step, unknown, or a row that draws a button.
    public let note: String?

    public init(id: String, displayName: String? = nil, installed: Bool = false,
                version: String? = nil, versionNumber: String? = nil,
                versionSource: String = "--version",
                builtVersion: String? = nil, upstreamVersion: String? = nil,
                relation: String = "unknown",
                updateAvailable: Bool? = nil, updatable: Bool = false,
                installPath: String? = nil, packages: [String] = [], note: String? = nil) {
        self.id = id
        self.displayName = displayName.flatMap { $0.isEmpty ? nil : $0 } ?? id
        self.installed = installed
        self.version = version.flatMap { $0.isEmpty ? nil : $0 }
        self.versionNumber = versionNumber.flatMap { $0.isEmpty ? nil : $0 }
        self.versionSource = versionSource
        self.builtVersion = builtVersion.flatMap { $0.isEmpty ? nil : $0 }
        self.upstreamVersion = upstreamVersion.flatMap { $0.isEmpty ? nil : $0 }
        self.relation = relation
        self.updateAvailable = updateAvailable
        self.updatable = updatable
        self.installPath = installPath.flatMap { $0.isEmpty ? nil : $0 }
        self.packages = packages
        self.note = note.flatMap { $0.isEmpty ? nil : $0 }
    }

    /// The version the row prints beside the name: the host's normalised number with one `v`, the
    /// raw line when the host found no number in it, or a plain admission that it said nothing.
    public var installedVersion: String {
        if let versionNumber { return "v\(versionNumber)" }
        return version ?? "no version"
    }

    /// The vendor's newest version as `→ 19.4.2`, only when it differs from the image's pin. **Not
    /// drawn on the Settings row**: that line is one line at a narrow width and the arrow truncated
    /// there (`image 2.4.3 → 2.4…`), so the row carries the installed number and the pin only. The
    /// web marker names the target, and the job's finished line keeps `from → to`; this stays the
    /// one expression of "upstream has moved past the pin".
    public var newerUpstream: String? {
        guard let upstreamVersion, upstreamVersion != builtVersion else { return nil }
        return "→ \(upstreamVersion)"
    }

    /// A newer version the image knows about is waiting.
    public var hasUpdate: Bool { updateAvailable == true }

    /// The installed version is the image's own pin. Never drawn from a `nil` answer.
    public var isUpToDate: Bool { updateAvailable == false }

    /// Why this row has no Update button, in one sentence. The host sends the sentence (`note`) so
    /// the Mac, the phone and the web page use the same words — including the image tag, which only
    /// the host can know. An older host that sends no note gets the same shape locally; an npm
    /// driver never reaches here with a button to draw.
    public var notUpdatableSentence: String? {
        guard !updatable else { return nil }
        if let note { return note }
        return "\(displayName) comes with this image rather than from npm; a harness update only "
            + "installs npm packages, so a newer image is how it moves forward."
    }

    static func decode(_ row: [String: Any]) -> HostHarness? {
        guard let id = (row["id"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty else { return nil }
        // Both `nil` (absent) and `NSNull` land here as no answer, which is what the host means by
        // "the image published no pin" — an unknown version, not a matching one.
        let updateAvailable = row["update_available"] as? Bool
        return HostHarness(id: id,
                           displayName: row["display_name"] as? String,
                           installed: (row["installed"] as? Bool) ?? false,
                           version: row["version"] as? String,
                           versionNumber: row["version_number"] as? String,
                           versionSource: (row["version_source"] as? String) ?? "--version",
                           builtVersion: row["built_version"] as? String,
                           upstreamVersion: row["upstream_version"] as? String,
                           relation: (row["relation"] as? String) ?? "unknown",
                           updateAvailable: updateAvailable,
                           // A host older than the field answers nothing; `false` is the safe
                           // reading, because it draws no button rather than one that would fail.
                           updatable: (row["updatable"] as? Bool) ?? false,
                           installPath: row["install_path"] as? String,
                           packages: (row["package"] as? [String]) ?? [],
                           note: row["note"] as? String)
    }
}

// MARK: - The job

/// One update job, from `POST /v1/harness/{driver}/update` (`202`) and every poll of
/// `GET /v1/harness/{driver}/update/{job}`.
///
/// The job — not a stream — is the answer because an `npm install` can take minutes: an app that is
/// backgrounded or a connection that drops keeps the id and asks again later, and still gets the
/// old → new version the installer actually observed.
public struct HarnessUpdateJob: Sendable, Equatable {
    public enum State: String, Sendable {
        case running
        case done
        case failed
    }

    public let id: String
    public let driver: String
    /// `nil` for a state this build does not know — a newer host's word. The poll keeps asking and
    /// gives up on its own deadline rather than inventing an ending.
    public let state: State?
    public let from: String?
    public let to: String?
    /// The host's own line: a stage while running, the reason when it failed.
    public let message: String?
    /// How many parked warm children the host closed, so the next turn starts the new binary.
    public let warmClosed: Int

    public init(id: String, driver: String, state: State?, from: String? = nil, to: String? = nil,
                message: String? = nil, warmClosed: Int = 0) {
        self.id = id
        self.driver = driver
        self.state = state
        self.from = from
        self.to = to
        self.message = message.flatMap { $0.isEmpty ? nil : $0 }
        self.warmClosed = warmClosed
    }

    static func decode(_ object: [String: Any]) -> HarnessUpdateJob? {
        guard let id = (object["id"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty,
              let driver = (object["driver"] as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines), !driver.isEmpty
        else { return nil }
        return HarnessUpdateJob(id: id,
                                driver: driver,
                                state: (object["state"] as? String).flatMap(State.init(rawValue:)),
                                from: object["from"] as? String,
                                to: object["to"] as? String,
                                message: object["message"] as? String,
                                warmClosed: (object["warm_closed"] as? NSNumber)?.intValue ?? 0)
    }
}

// MARK: - What one row is doing about it

/// One driver's update, as the pane draws it. `idle` is the ordinary state and is never stored;
/// `refused` carries the **host's** sentence, because a refusal is written for the person and a
/// status code is not.
public enum HarnessUpdateState: Sendable, Equatable {
    case idle
    case running(HarnessUpdateProgress)
    /// Finished, with what the installer observed. `closedWarmSessions` is the host's count of
    /// parked children it closed, so the row can say plainly whether any were open.
    case done(from: String?, to: String?, closedWarmSessions: Int)
    case refused(String)

    public var isRunning: Bool {
        if case .running = self { return true }
        return false
    }

    /// `from → to`, and whether warmed sessions were closed — the two facts a person needs after an
    /// install, in one sentence.
    public var finishedSentence: String? {
        guard case .done(let from, let to, let closed) = self else { return nil }
        let moved = "\(from ?? "an earlier version") → \(to ?? "a version the host did not print")"
        guard closed > 0 else {
            return "Updated \(moved); no warmed sessions were open."
        }
        return "Updated \(moved); \(closed) warmed "
            + (closed == 1 ? "session was" : "sessions were") + " closed."
    }
}

/// How far a running install has got, in the only two facts the host gives: its own stage line and
/// how long the job has been open. No percentage is invented — an `npm install` cannot report one.
public struct HarnessUpdateProgress: Sendable, Equatable {
    /// The host's message for the stage (`starting`, `installing … into …`), when it sent one.
    public let note: String?
    public let elapsed: TimeInterval

    public init(note: String? = nil, elapsed: TimeInterval = 0) {
        self.note = note
        self.elapsed = elapsed
    }

    /// `Installing — starting · 12 s`, with the host's note in the middle only when it said one.
    public var line: String {
        var parts: [String] = ["Installing"]
        if let note, !note.isEmpty { parts.append(note) }
        parts.append(Self.duration(elapsed))
        return parts.joined(separator: " · ")
    }

    /// `12 s`, `1 m 20 s`, `1 h 4 m` — a clock a person reads without counting digits.
    private static func duration(_ seconds: TimeInterval) -> String {
        let total = Int(seconds.rounded())
        if total < 60 { return "\(total) s" }
        let minutes = total / 60
        if minutes < 60 {
            let rest = total % 60
            return rest == 0 ? "\(minutes) m" : "\(minutes) m \(rest) s"
        }
        return "\(minutes / 60) h \(minutes % 60) m"
    }
}
