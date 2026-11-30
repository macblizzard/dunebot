import Foundation
import DuneKit
import Security

/// Keeps this Mac's pairing so a relaunch resumes the host instead of asking for a code again.
///
/// Both halves are one item: the URL is not a secret, but the refresh token is — it mints socket
/// tickets — so the two travel together rather than one half landing in a plist next to a token.
///
/// ## Why there is more than one place
///
/// The app ships **unsigned** (FlareStore sideloading). A data-protection keychain item
/// (`kSecUseDataProtectionKeychain`) needs an application identifier, which only a signed build has:
/// unsigned, `SecItemAdd` answers `errSecMissingEntitlement` (-34018), and the old code treated that
/// as "not persisted" — so the pairing lived in memory only and every relaunch asked for a new code.
/// The login keychain needs no entitlement, but it binds the item to the app's signature, and every
/// downloaded build has a new one, so a read can prompt and a denied prompt is a read that fails.
///
/// So the item is written to *both* Keychain variants and to a file, and read from whichever answers
/// first:
///
/// 1. `dataProtectionKeychain` — signed builds; this-device-only, never leaves the Mac.
/// 2. `loginKeychain` — unsigned builds the system still lets through.
/// 3. `file` — `~/Library/Application Support/Dunebot/pairing.json`, mode `0600`, excluded from
///    backups. This is what actually keeps an unsigned install paired, and Settings says so instead
///    of pretending the Keychain holds it.
///
/// `clear()` removes all three, so an unpair leaves nothing behind.
final class PairingStore {

    enum Storage: String, Equatable {
        case dataProtectionKeychain
        case loginKeychain
        case file

        /// What to tell the person, in one clause.
        var description: String {
            switch self {
            case .dataProtectionKeychain:
                return "the Keychain (this Mac only)"
            case .loginKeychain:
                return "the login Keychain"
            case .file:
                return "a user-only file (mode 0600, not backed up) — this unsigned build cannot use the Keychain"
            }
        }
    }

    private static let service = "dev.dunebot.app.mac.pairing"
    /// One Keychain item holds **every** saved host, filed under one account.
    ///
    /// One item rather than one per host: the roster is a handful of records, one item is one
    /// prompt on a build that has to ask, and the signed-out rows live here too (a row with no
    /// credential is a row, not a secret).
    private static let account = "hosts"
    private static let fileName = "pairings.json"
    /// What the builds before multi-host wrote: one item, one file, one host. Read once, migrated
    /// into the list above, then deleted.
    private static let legacyAccount = "host"
    private static let legacyFileName = "pairing.json"

    /// `false` when nothing could be written, so pairing is session-only.
    private(set) var persisted = false
    /// Where the item was last written, or found on load.
    private(set) var storage: Storage?
    /// The last `OSStatus` the Keychain gave, kept for the log and the diagnostics sheet.
    private(set) var lastKeychainStatus: OSStatus?

    // MARK: Read / write

    /// Every saved host, most recent first.
    ///
    /// A record whose credential was signed out of is in this list too — it is a row the picker
    /// draws and Settings offers, and `hasCredential` is what says it needs a password.
    func savedAddresses() -> [PairingAddress] {
        if let data = read(),
           let list = try? JSONDecoder().decode([PairingAddress].self, from: data) {
            return list
        }
        // The single-host shape this app shipped before multi-host: one record, no list. Returned
        // as a one-row roster so every caller reads the same type, and migrated by the next save.
        if let legacy = legacyAddress() { return [legacy] }
        storage = nil
        persisted = false
        return []
    }

    /// The host to open with: the last one used. Kept as the one accessor the launch path reads.
    ///
    /// A row with no credential is **not** a host to open: the launch must show the connect step
    /// for it (or the picker, when several are saved) rather than a shell pointed at a host it
    /// cannot dial.
    func savedAddress() -> PairingAddress? {
        savedAddresses().first(where: { $0.hasCredential })
    }

    /// Write the whole roster.
    ///
    /// The Keychain first in both variants, then the `0600` file, exactly as one record was written
    /// before: the file is the copy an unsigned build can always write, and a Keychain prompt the
    /// owner denied must not cost them the list.
    @discardableResult
    func save(_ addresses: [PairingAddress]) -> Storage? {
        guard let data = try? JSONEncoder().encode(addresses) else {
            persisted = false
            storage = nil
            ClientLog.note("saved hosts could not be encoded", level: .error, category: "pairing")
            return nil
        }

        // Replace, not add: SecItemAdd fails with errSecDuplicateItem on a second save.
        deleteKeychain()

        var written: [Storage] = []
        for variant in [Storage.dataProtectionKeychain, .loginKeychain] {
            let status = addKeychain(data, to: variant)
            lastKeychainStatus = status
            if status == errSecSuccess { written.append(variant) }
        }

        // The durable copy for an unsigned build, and the one a denied Keychain prompt cannot take
        // away. `0600`, this user only, no backup.
        if writeFile(data) { written.append(.file) }

        persisted = !written.isEmpty
        storage = written.first

        if !persisted {
            ClientLog.note(
                "saved hosts are session-only — Keychain refused (OSStatus \(lastKeychainStatus ?? 0)) and the file could not be written",
                level: .error,
                category: "pairing")
        } else if !written.contains(.dataProtectionKeychain) {
            ClientLog.note(
                "saved hosts stored in \(written.map(\.rawValue).joined(separator: " + ")) — no data-protection item (OSStatus \(lastKeychainStatus ?? 0)); expected on an unsigned build",
                level: .warning,
                category: "pairing")
        } else {
            ClientLog.note("saved hosts stored in \(written.map(\.rawValue).joined(separator: " + "))",
                           category: "pairing")
        }
        // The old single record is gone the moment the list holds it: leaving it behind means a
        // later read could resurrect a host the owner has since signed out of.
        deleteLegacy()
        return storage
    }

    /// Remember one host, replacing any record for the same origin and moving it to the front.
    ///
    /// Keyed on the origin, not on the display name: signing in to the same machine under two names
    /// must not make two rows, and two machines with the same first label must not overwrite each
    /// other.
    @discardableResult
    func save(_ address: PairingAddress) -> Storage? {
        var list = savedAddresses().filter { $0.originString != address.originString }
        list.insert(address, at: 0)
        return save(Array(list.prefix(PairingStore.limit)))
    }

    /// Forget every host: the credential and the rows.
    func clear() {
        deleteKeychain()
        removeFile()
        deleteLegacy()
        persisted = false
        storage = nil
    }

    /// Sign one host out of the list — its credential and, when nothing else is left, the row too.
    func remove(origin: String) {
        let remaining = savedAddresses().filter { $0.originString != origin }
        if remaining.isEmpty {
            clear()
        } else {
            save(remaining)
        }
    }

    /// Eight hosts is the whole roster: more than the picker has room for, fewer than a scroll.
    static let limit = 8


    // MARK: Remembered hosts

    /// The hosts this Mac has signed in to, most recent first — **names only**.
    ///
    /// A separate file on purpose: the credential is the item above (Keychain, or the `0600`
    /// `pairing.json`), and the list a sign-in form offers must not be able to hold a token. Nothing
    /// in `KnownHosts` has a field one could be written into, so a copy of this file leaks nothing.
    private var knownHostsFileURL: URL {
        directoryURL.appendingPathComponent("known-hosts.json", isDirectory: false)
    }

    func savedKnownHosts() -> KnownHosts {
        guard let data = try? Data(contentsOf: knownHostsFileURL),
              let hosts = try? JSONDecoder().decode(KnownHosts.self, from: data) else {
            return KnownHosts()
        }
        return hosts
    }

    func saveKnownHosts(_ hosts: KnownHosts) {
        guard let data = try? JSONEncoder().encode(hosts) else { return }
        do {
            try FileManager.default.createDirectory(at: directoryURL,
                                                    withIntermediateDirectories: true,
                                                    attributes: [.posixPermissions: 0o700])
            try data.write(to: knownHostsFileURL, options: [.atomic])
            try FileManager.default.setAttributes([.posixPermissions: 0o600],
                                                  ofItemAtPath: knownHostsFileURL.path)
        } catch {
            // A convenience list is not worth an error dialog; the sign-in form still takes a host.
            ClientLog.note("known-host list could not be written: \(error.localizedDescription)",
                           level: .warning,
                           category: "pairing")
        }
    }

    // MARK: Keychain

    /// Read the Keychain first — it is the copy that a stolen disk alone cannot open — then the file,
    /// which is what an unsigned build actually has.
    private func read() -> Data? {
        for variant in [Storage.dataProtectionKeychain, .loginKeychain] {
            if let data = readKeychain(from: variant) {
                storage = variant
                persisted = true
                return data
            }
        }
        if let data = readFile() {
            storage = .file
            persisted = true
            return data
        }
        return nil
    }

    private func query(for storage: Storage) -> [String: Any] {
        query(for: storage, account: PairingStore.account)
    }

    private func query(for storage: Storage, account: String) -> [String: Any] {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: PairingStore.service,
            kSecAttrAccount as String: account,
        ]
        if storage == .dataProtectionKeychain {
            query[kSecUseDataProtectionKeychain as String] = true
        }
        return query
    }

    private func addKeychain(_ data: Data, to storage: Storage) -> OSStatus {
        var query = query(for: storage)
        query[kSecValueData as String] = data
        // Inert on the file-based login keychain, meaningful in the data-protection one.
        query[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(query as CFDictionary, nil)
    }

    private func readKeychain(from storage: Storage) -> Data? {
        var query = query(for: storage)
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status != errSecSuccess {
            // errSecItemNotFound is ordinary on a fresh install; anything else is worth a line.
            if status != errSecItemNotFound { lastKeychainStatus = status }
            return nil
        }
        return item as? Data
    }

    private func deleteKeychain() {
        for variant in [Storage.dataProtectionKeychain, .loginKeychain] {
            _ = SecItemDelete(query(for: variant) as CFDictionary)
        }
    }

    // MARK: File

    /// The one record a build before multi-host wrote, decoded under the same shape.
    ///
    /// Read from the Keychain's old account first, then the old file. A v1 record is a
    /// `PairingAddress` and nothing else, so it decodes with the same decoder — which is the whole
    /// migration, plus the `save` that follows it.
    private func legacyAddress() -> PairingAddress? {
        for variant in [Storage.dataProtectionKeychain, .loginKeychain] {
            var query = query(for: variant, account: PairingStore.legacyAccount)
            query[kSecReturnData as String] = true
            query[kSecMatchLimit as String] = kSecMatchLimitOne
            var item: CFTypeRef?
            guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess,
                  let data = item as? Data else { continue }
            if let address = try? JSONDecoder().decode(PairingAddress.self, from: data) {
                storage = variant
                persisted = true
                return address
            }
        }
        guard let data = try? Data(contentsOf: legacyFileURL),
              let address = try? JSONDecoder().decode(PairingAddress.self, from: data) else {
            return nil
        }
        storage = .file
        persisted = true
        return address
    }

    private func deleteLegacy() {
        for variant in [Storage.dataProtectionKeychain, .loginKeychain] {
            _ = SecItemDelete(query(for: variant, account: PairingStore.legacyAccount) as CFDictionary)
        }
        try? FileManager.default.removeItem(at: legacyFileURL)
    }

    private var directoryURL: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library/Application Support")
        return base.appendingPathComponent("Dunebot", isDirectory: true)
    }

    private var fileURL: URL {
        directoryURL.appendingPathComponent(PairingStore.fileName, isDirectory: false)
    }

    private var legacyFileURL: URL {
        directoryURL.appendingPathComponent(PairingStore.legacyFileName, isDirectory: false)
    }

    private func writeFile(_ data: Data) -> Bool {
        let manager = FileManager.default
        do {
            try manager.createDirectory(at: directoryURL,
                                        withIntermediateDirectories: true,
                                        attributes: [.posixPermissions: 0o700])
            try data.write(to: fileURL, options: [.atomic])
            try manager.setAttributes([.posixPermissions: 0o600], ofItemAtPath: fileURL.path)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            var url = fileURL
            try? url.setResourceValues(values)
            return true
        } catch {
            ClientLog.note("pairing file could not be written: \(error.localizedDescription)",
                           level: .error,
                           category: "pairing")
            return false
        }
    }

    private func readFile() -> Data? {
        try? Data(contentsOf: fileURL)
    }

    private func removeFile() {
        try? FileManager.default.removeItem(at: fileURL)
    }
}
