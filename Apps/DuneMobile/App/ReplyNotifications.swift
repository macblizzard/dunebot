import BackgroundTasks
import Combine
import Foundation
import DuneAppKit
import DuneKit
import UIKit
import UserNotifications

/// Banners and the app-icon badge on the phone.
///
/// iOS has no long-lived socket to hang a notification on: the moment the app leaves the
/// foreground the WebSocket is torn down, so "a reply arrived while you were elsewhere" cannot be
/// observed from inside the app. There are exactly two levers, and this file owns both:
///
/// 1. **While the app is running** — the bot-list sweep reports a reply, `AppModel` decides it
///    deserves a banner, and this posts it, foreground included: the model already refused the bot
///    whose transcript is on screen, so what is left is a reply from *another* bot, which is exactly
///    what a notice exists for.
/// 2. **While it is suspended** — `ReplyBackgroundRefresh` asks iOS for a background refresh, reads
///    the same previews endpoint over the bridge, and posts a local notification for each bot that
///    wrote something new. This is genuinely instant only when the app is alive; suspended, it runs
///    on iOS's schedule (typically tens of minutes), which is the honest ceiling for a sideloaded
///    build — true remote push needs an APNs entitlement a personal-team install cannot carry.
@MainActor
final class MobileReplyNotifier: NSObject, ObservableObject, UNUserNotificationCenterDelegate {

    static let shared = MobileReplyNotifier()

    /// Set by the shell: tapping a banner opens that bot.
    var onGraphite: ((String) -> Void)?
    /// Set by the shell: tapping a group-chat banner opens that room.
    var onOpenRoom: ((String) -> Void)?
    /// Optional host/bot scope check for notification approval actions. The shell validates this
    /// against the currently paired host and pending requests before an old action can be applied.
    var validateApprovalScope: ((String?, String?, String) -> Bool)?

    /// Set by the shell: a banner means a reply this device has not drawn yet, so the wire is woken
    /// now instead of on the transport's own backoff clock.
    ///
    /// The banner and the message travel different paths — the sweep that finds a reply is an HTTP
    /// read through the bridge, the transcript needs the WebSocket — and a socket in backoff is
    /// asleep for up to 30 s at a time. That gap is what made a message arrive "some time after" the
    /// notification for it.
    var onWake: (() -> Void)?

    @Published private(set) var authorization: UNAuthorizationStatus = .notDetermined
    @Published private(set) var deliveryError: String?

    /// The in-app reply capsule while the app is active. The system banner is only for a
    /// suspended app; while the owner is in another chat a glass capsule under the top edge does
    /// the job without covering the screen with a banner. A newer reply takes its place and counts
    /// the others ("+N"); it leaves by itself after a few seconds unless VoiceOver is running.
    @Published private(set) var peek: ReplyPeekNotice?
    private var peekNote: ReplyNotification?
    private var peekTask: Task<Void, Never>?
    private let peekDuration: TimeInterval = 4.5

    private var askedOnce = false
    private let center = UNUserNotificationCenter.current()

    /// Approval notices carry Approve Once / Deny right on the banner (and Apple Watch), so a
    /// blocked turn can be answered without opening the app. The request itself rides in
    /// `userInfo` as JSON so the action knows exactly what it is answering.
    private static let approvalCategory = "DUNEBOT_APPROVAL"
    private static let approveAction = "DUNEBOT_APPROVE"
    private static let denyAction = "DUNEBOT_DENY"
    var onApprovalAction: ((ServerRequest, Bool) -> Void)?

    private struct ApprovalWire: Codable {
        let id: RPCID
        let method: String
        let params: JSONValue
        let hostID: String?
        let botID: String?
    }

    private static func approvalCategoryObject() -> UNNotificationCategory {
        let approve = UNNotificationAction(identifier: approveAction, title: "Approve Once", options: [])
        let deny = UNNotificationAction(identifier: denyAction, title: "Deny", options: [.destructive])
        return UNNotificationCategory(identifier: approvalCategory,
                                      actions: [approve, deny],
                                      intentIdentifiers: [],
                                      options: [])
    }

    private static func decodeApproval(_ raw: String) -> (request: ServerRequest, hostID: String?, botID: String?)? {
        guard let data = raw.data(using: .utf8),
              let wire = try? JSONDecoder().decode(ApprovalWire.self, from: data) else { return nil }
        return (ServerRequest(id: wire.id, method: wire.method, params: wire.params), wire.hostID, wire.botID)
    }

    var isAllowed: Bool {
        authorization == .authorized || authorization == .provisional || authorization == .ephemeral
    }

    func requestAuthorizationIfNeeded() {
        center.setNotificationCategories([Self.approvalCategoryObject()])
        guard !askedOnce else { return }
        askedOnce = true
        center.delegate = self
        center.requestAuthorization(options: [.alert, .sound, .badge]) { [weak self] granted, error in
            Task { @MainActor in
                self?.refreshAuthorization()
                if let error {
                    self?.deliveryError = error.localizedDescription
                    ClientLog.note("notification authorization refused: \(error.localizedDescription)",
                                   level: .warning, category: "notifications")
                } else if !granted {
                    ClientLog.note("notifications turned off for this app in Settings",
                                   level: .warning, category: "notifications")
                }
            }
        }
    }

    func refreshAuthorization() {
        center.getNotificationSettings { [weak self] settings in
            Task { @MainActor in self?.authorization = settings.authorizationStatus }
        }
    }

    /// Post the banner for a reply the model has already judged worth one.
    ///
    /// It is posted in the foreground too. The decision has already been made where it belongs — in
    /// `ReplyNotificationPolicy`, which refuses the bot whose transcript is on screen and any bot the
    /// user quieted — so a reply from *another* bot while this one is being read is exactly the case
    /// a notice exists for. Dropping the active case made a background-only feature out of one that
    /// works while the app is open (reported 2026-11-14: "the banner isn't showing any more"), and
    /// `willPresent` below is what lets iOS draw it over the app.
    func post(_ note: ReplyNotification) {
        // This device has just learned about a reply it has not drawn: wake the wire before the
        // banner is even added, so the chat can catch up in the same second.
        onWake?()
        // Active app: the in-app capsule takes over from the system banner. The policy has already
        // refused the bot whose transcript is on screen and any bot the owner quieted, so every
        // note here is one for another chat and deserves this quiet notice.
        if UIApplication.shared.applicationState == .active {
            showPeek(note)
            updateBadge(note.badge)
            return
        }
        let content = UNMutableNotificationContent()
        content.title = note.botName
        content.body = note.body
        content.sound = .default
        content.threadIdentifier = note.threadIdentifier
        var info: [String: Any] = ["botID": note.botID,
                                   "deepLink": note.deepLink,
                                   "eventID": note.identity]
        if let hostID = note.hostID { info["hostID"] = hostID }
        if let roomID = note.roomID { info["roomID"] = roomID }
        content.userInfo = info
        if let attachment = MobileFaceCache.attachment(for: note.botID) {
            content.attachments = [attachment]
        }
        let request = UNNotificationRequest(identifier: note.identity, content: content, trigger: nil)
        center.add(request) { [weak self] error in
            guard let error else { return }
            Task { @MainActor in
                self?.deliveryError = error.localizedDescription
                ClientLog.note("notification post failed: \(error.localizedDescription)",
                               level: .error, category: "notifications")
            }
        }
        updateBadge(note.badge)
    }

    /// Replace the capsule with this reply, counting any earlier one that is still on screen.
    private func showPeek(_ note: ReplyNotification) {
        let others: Int
        if let current = peek {
            others = current.id == note.identity ? current.others : current.others + 1
        } else {
            others = 0
        }
        let notice = ReplyPeekNotice(id: note.identity, botID: note.roomID ?? note.botID,
                                     botName: note.botName, body: note.body, others: others)
        peekNote = note
        peek = notice
        peekTask?.cancel()
        let hold = UIAccessibility.isVoiceOverRunning ? peekDuration * 2 : peekDuration
        peekTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(hold * 1_000_000_000))
            guard !Task.isCancelled else { return }
            guard let self, self.peek?.id == notice.id else { return }
            self.peek = nil
        }
        UINotificationFeedbackGenerator().notificationOccurred(.success)
    }

    /// An approval arrived while the app is not active: post a local notice carrying Approve
    /// Once / Deny. Active app uses the composer dock instead, so no banner is posted here.
    func postApproval(botID: String, botName: String, hostID: String? = nil, request: ServerRequest) {
        guard UIApplication.shared.applicationState != .active else { return }
        let presentation = PendingRequestPresentation(request)
        guard presentation.isApproval else { return }
        let wire = ApprovalWire(id: request.id, method: request.method, params: request.params,
                                hostID: hostID, botID: botID)
        guard let data = try? JSONEncoder().encode(wire),
              let raw = String(data: data, encoding: .utf8) else { return }
        let content = UNMutableNotificationContent()
        content.title = "\(botName) · Approval needed"
        content.body = presentation.command
        content.sound = .default
        content.categoryIdentifier = Self.approvalCategory
        content.threadIdentifier = "approval.\(hostID ?? "host").\(botID)"
        var info: [String: Any] = ["botID": botID, "requestID": "\(request.id)", "request": raw]
        if let hostID { info["hostID"] = hostID }
        content.userInfo = info
        let id = "approval-\(request.id)"
        center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil)) { [weak self] error in
            guard let error else { return }
            Task { @MainActor in
                self?.deliveryError = error.localizedDescription
            }
        }
    }

    /// The request was answered, declined or withdrawn elsewhere: take its notice down.
    func clearApproval(id: String) {
        let ids = ["approval-\(id)"]
        center.removePendingNotificationRequests(withIdentifiers: ids)
        center.removeDeliveredNotifications(withIdentifiers: ids)
    }

    /// A tap on the capsule opens that bot's chat and wakes the wire first, the same path a
    /// tapped system banner takes.
    func openPeek() {
        guard let notice = peek else { return }
        onWake?()
        if let roomID = peekNote?.roomID {
            onOpenRoom?(roomID)
        } else {
            onGraphite?(peekNote?.botID ?? notice.botID)
        }
        dismissPeek()
    }

    func dismissPeek() {
        peekTask?.cancel()
        peekTask = nil
        peek = nil
        peekNote = nil
    }

    /// The app icon's number. Zero clears it; the policy has already clamped the ceiling.
    func updateBadge(_ count: Int) {
        center.setBadgeCount(max(0, count)) { error in
            guard let error else { return }
            ClientLog.note("app badge update failed: \(error.localizedDescription)",
                           level: .warning, category: "notifications")
        }
    }

    /// Read-state reconciliation: remove delivered/pending reply alerts for a conversation that
    /// was actually read (bot id, or `room:<id>`). Approval notices have their own cleanup path.
    func clearDelivered(for conversationID: String) {
        guard !conversationID.isEmpty else { return }
        let roomTarget = conversationID.hasPrefix("room:") ? String(conversationID.dropFirst(5)) : nil
        let botTarget = roomTarget == nil ? conversationID : nil
        center.getDeliveredNotifications { notifications in
            let ids = notifications.compactMap { item -> String? in
                let info = item.request.content.userInfo
                if item.request.identifier.hasPrefix("approval-") { return nil }
                if let roomTarget, (info["roomID"] as? String) == roomTarget { return item.request.identifier }
                if let botTarget, (info["botID"] as? String) == botTarget,
                   info["roomID"] == nil { return item.request.identifier }
                return nil
            }
            if !ids.isEmpty { self.center.removeDeliveredNotifications(withIdentifiers: ids) }
        }
        center.getPendingNotificationRequests { requests in
            let ids = requests.compactMap { req -> String? in
                let info = req.content.userInfo
                if req.identifier.hasPrefix("approval-") { return nil }
                if let roomTarget, (info["roomID"] as? String) == roomTarget { return req.identifier }
                if let botTarget, (info["botID"] as? String) == botTarget,
                   info["roomID"] == nil { return req.identifier }
                return nil
            }
            if !ids.isEmpty { self.center.removePendingNotificationRequests(withIdentifiers: ids) }
        }
    }

    // MARK: UNUserNotificationCenterDelegate

    /// A banner that reached the centre was already judged worth showing: `post(_:)` drops the
    /// foreground case before the request is ever added, so this only has to allow it.
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
                                            willPresent notification: UNNotification,
                                            withCompletionHandler completionHandler:
                                            @escaping (UNNotificationPresentationOptions) -> Void) {
        // The banner and the message are two paths to the same reply: the sweep that found it is
        // HTTP, the transcript needs the socket. Waking it here is what keeps the two within a
        // second of each other.
        Task { @MainActor in self.onWake?() }
        completionHandler([.banner, .list, .sound])
    }

    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
                                            didReceive response: UNNotificationResponse,
                                            withCompletionHandler completionHandler: @escaping () -> Void) {
        let userInfo = response.notification.request.content.userInfo
        let botID = userInfo["botID"] as? String
        let action = response.actionIdentifier
        let approvalWire = (userInfo["request"] as? String).flatMap(Self.decodeApproval)
        let approvalHost = approvalWire?.hostID ?? userInfo["hostID"] as? String
        Task { @MainActor in
            // A tapped banner is the strongest evidence there is that the user wants this bot's
            // message now: wake the wire before the screen even opens.
            self.onWake?()
            if let botID {
                if let roomID = userInfo["roomID"] as? String { self.onOpenRoom?(roomID) }
                else { self.onGraphite?(botID) }
            }
            if let approvalWire {
                let approvalRequest = approvalWire.request
                let scopedHost = approvalWire.hostID ?? userInfo["hostID"] as? String
                let scopedBot = approvalWire.botID ?? botID
                if action == Self.approveAction || action == Self.denyAction {
                    if let validate = self.validateApprovalScope,
                       !validate(scopedHost, scopedBot, "\(approvalRequest.id)") { return }
                }
                if action == Self.approveAction {
                    self.onApprovalAction?(approvalRequest, true)
                } else if action == Self.denyAction {
                    self.onApprovalAction?(approvalRequest, false)
                }
            }
        }
        completionHandler()
    }
}

/// The suspended-app half: one background refresh that reads the bridge's previews feed and turns
/// whatever is new into local notifications.
///
/// Registration has to happen before `didFinishLaunching` returns, so the app's `init` calls
/// `register()`. Everything it needs is on disk — `HostStore` restores the paired host from
/// `UserDefaults` and the refresh token from the Keychain without any UI — which is what makes this
/// runnable when no window exists.
enum ReplyBackgroundRefresh {

    static let taskIdentifier = "dev.dunebot.app.mobile.refresh"

    /// iOS treats this as a *hint*: it decides when (and whether) the refresh runs, and a refresh
    /// that takes too long is killed. Fifteen minutes is the earliest a request may fire.
    static let requestedInterval: TimeInterval = 15 * 60

    /// Never more than this many banners from one refresh. A morning of cron output should not
    /// arrive as nine separate notices.
    private static let bannersPerRefresh = 3

    static func register() {
        BGTaskScheduler.shared.register(forTaskWithIdentifier: taskIdentifier, using: nil) { task in
            guard let refresh = task as? BGAppRefreshTask else {
                task.setTaskCompleted(success: false)
                return
            }
            let work = Task { await run() }
            refresh.expirationHandler = { work.cancel() }
            Task {
                let finished = await work.value
                refresh.setTaskCompleted(success: finished)
                schedule()
            }
        }
    }

    static func schedule(after interval: TimeInterval = requestedInterval) {
        let request = BGAppRefreshTaskRequest(identifier: taskIdentifier)
        request.earliestBeginDate = Date(timeIntervalSinceNow: max(60, interval))
        do {
            try BGTaskScheduler.shared.submit(request)
        } catch {
            // A simulator, or a device that has exhausted its background budget: the feature
            // degrades to "badge while running" and says so in the log rather than failing silently.
            ClientLog.note("background refresh not scheduled: \(error.localizedDescription)",
                           level: .warning, category: "notifications")
        }
    }

    static func cancel() {
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: taskIdentifier)
    }

    // MARK: One refresh

    private static func run() async -> Bool {
        let defaults = AppModel.defaults
        // `HostStore` is main-actor isolated (it publishes the pairing), so the credentials are
        // read on the main actor and carried out as plain values. Two strings and a URL are all
        // this needs; nothing about the store outlives the hop.
        let credentials = await MainActor.run { () -> (host: PairedHost, source: HostCredential.Source)? in
            let store = HostStore()
            guard let host = store.host, let source = store.credentialSource else { return nil }
            return (host, source)
        }
        guard let (host, source) = credentials else { return false }
        // The switch is the app's own, so a user who turned banners off is not woken by them.
        let enabled = (defaults.object(forKey: "dunebot.notifications.enabled") as? Bool) ?? true
        guard enabled else { return true }

        do {
            // The access token, not a ticket: this is a POST to `/v1/bots/previews`, and a
            // one-use ticket is spent by the request that carries it.
            let bearer = try await BotIconService.bearer(baseURL: host.baseURL, source: source)
            // What this device has read (`lastRead`) and what it has already announced
            // (`notified`) are two different facts: opening a chat moves the first, posting a
            // banner moves the second, and only the second is written from here.
            let readMarks = marks(host: host.host, prefix: "dunebot.lastRead.")
            let announced = marks(host: host.host, prefix: notifiedPrefix)
            let mutedKey = "dunebot.notifications.muted.\(host.host)"
            let muted = Set(defaults.stringArray(forKey: mutedKey) ?? [String]())

            var request = URLRequest(url: host.baseURL.appendingPathComponent("v1/bots/previews"))
            request.httpMethod = "POST"
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
            request.httpBody = try JSONSerialization.data(withJSONObject: ["since": readMarks])

            let (data, response) = try await URLSession.shared.data(for: request)
            guard let http = response as? HTTPURLResponse, (200 ..< 300).contains(http.statusCode) else {
                ClientLog.note("background refresh refused (HTTP \((response as? HTTPURLResponse)?.statusCode ?? -1))",
                               level: .warning, category: "notifications")
                return false
            }

            let feed = BotPreviewFeed.decode(data)
            let badge = ReplyNotificationPolicy.badge(unread: feed.unread)
            let center = UNUserNotificationCenter.current()
            center.setBadgeCount(badge, withCompletionHandler: nil)

            // Only bots with a *mark* can be new: a bot this device has never opened seeds its
            // mark on first sight (the same rule the unread badge follows), so a fresh install
            // does not announce a week of history.
            var fresh: [(bot: String, note: ReplyNotification)] = []
            for (bot, preview) in feed.previews {
                guard !muted.contains(bot) else { continue }
                // The host preview can be the owner's own newest message. Only a bot answer is a
                // reply worth a banner; a message sent from another device is not news here.
                guard preview.role == "assistant" else { continue }
                guard let timestamp = preview.timestamp, timestamp > 0 else { continue }
                guard let mark = readMarks[bot], timestamp > mark else { continue }
                guard timestamp > (announced[bot] ?? 0) else { continue }
                fresh.append((bot, ReplyNotification(botID: bot,
                                                     botName: ReplyNotificationPolicy.title(botName: nil, botID: bot),
                                                     body: ReplyNotificationPolicy.completionBody(preview.text),
                                                     badge: badge,
                                                     at: Date(timeIntervalSince1970: timestamp),
                                                     hostID: host.host)))
            }

            guard !fresh.isEmpty else { return true }
            // Durable ledger separation: a scheduling/provider acknowledgement is required before
            // the announced mark advances. A denied/failed add leaves the event retryable instead
            // of permanently consuming the result.
            let ordered = fresh.sorted { $0.note.at > $1.note.at }
            var advanced: [String: Double] = [:]
            var scheduled = 0
            for entry in ordered.prefix(bannersPerRefresh) {
                let ok = await post(entry.note, center: center)
                if ok {
                    scheduled += 1
                    advanced[entry.bot] = entry.note.at.timeIntervalSince1970
                } else {
                    ClientLog.note("background notification not scheduled for \(entry.bot); will retry",
                                   level: .warning, category: "notifications")
                }
            }
            if scheduled > 0 {
                persistNotified(host: host.host, marks: advanced)
            }
            if ordered.count > bannersPerRefresh {
                let extras = Array(ordered.dropFirst(bannersPerRefresh))
                let count = extras.count
                let summary = UNMutableNotificationContent()
                summary.title = "Dunebot"
                summary.body = count == 1 ? "One more bot replied." : "\(count) more bots replied."
                summary.sound = .default
                summary.threadIdentifier = "dunebot.\(host.host).summary"
                let summaryID = "summary-\(host.host)-\(Int(Date().timeIntervalSince1970))"
                let ok = await add(UNNotificationRequest(identifier: summaryID, content: summary, trigger: nil),
                                   center: center)
                if ok {
                    var extraMarks: [String: Double] = [:]
                    for entry in extras { extraMarks[entry.bot] = entry.note.at.timeIntervalSince1970 }
                    persistNotified(host: host.host, marks: extraMarks)
                    scheduled += count
                } else {
                    ClientLog.note("background summary notification not scheduled; will retry",
                                   level: .warning, category: "notifications")
                }
            }

            ClientLog.note("background refresh: \(fresh.count) new replies, \(scheduled) scheduled, badge \(badge)",
                           level: .info, category: "notifications")
            return true
        } catch {
            ClientLog.note("background refresh failed: \(error.localizedDescription)",
                           level: .warning, category: "notifications")
            return false
        }
    }

    private static func add(_ request: UNNotificationRequest,
                            center: UNUserNotificationCenter) async -> Bool {
        await withCheckedContinuation { continuation in
            center.add(request) { error in
                if let error {
                    ClientLog.note("background notification add failed: \(error.localizedDescription)",
                                   level: .warning, category: "notifications")
                }
                continuation.resume(returning: error == nil)
            }
        }
    }

    private static func post(_ note: ReplyNotification, center: UNUserNotificationCenter) async -> Bool {
        let content = UNMutableNotificationContent()
        content.title = note.botName
        content.body = note.body
        content.sound = .default
        content.threadIdentifier = note.threadIdentifier
        var info: [String: Any] = ["botID": note.botID,
                                   "deepLink": note.deepLink,
                                   "eventID": note.identity]
        if let hostID = note.hostID { info["hostID"] = hostID }
        if let roomID = note.roomID { info["roomID"] = roomID }
        content.userInfo = info
        // The background sweep cannot render, so it uses the face the last launch cached.
        if let attachment = MobileFaceCache.attachment(for: note.botID) {
            content.attachments = [attachment]
        }
        return await add(UNNotificationRequest(identifier: note.identity, content: content, trigger: nil),
                         center: center)
    }

    // MARK: Stored marks

    private static let notifiedPrefix = "dunebot.notified."

    /// The marks a sweep compares against: what this device has actually read (`dunebot.lastRead.<host>`)
    /// and, separately, what it has already announced (`dunebot.notified.<host>`).
    private static func marks(host: String, prefix: String) -> [String: Double] {
        AppModel.defaults.dictionary(forKey: prefix + host) as? [String: Double] ?? [:]
    }

    /// Advance the announced marks only. Reading a message is a user action; announcing it is not,
    /// so the same dict the unread badge uses is never written from here.
    private static func persistNotified(host: String, marks: [String: Double]) {
        guard !marks.isEmpty else { return }
        var stored = Self.marks(host: host, prefix: notifiedPrefix)
        for (bot, timestamp) in marks { stored[bot] = max(stored[bot] ?? 0, timestamp) }
        AppModel.defaults.set(stored, forKey: notifiedPrefix + host)
    }
}
