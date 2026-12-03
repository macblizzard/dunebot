import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

// MARK: - The bridge's pointer

/// Which stored session is *this bot's* one conversation, as the bridge knows it.
///
/// The apps used to answer that question from their own `UserDefaults`, one key per bot per
/// device, so the phone and the Mac minted two different sessions for one bot. The bridge now
/// owns the answer (`GET`/`PUT /v1/bots/{profile}/session`, device-authenticated like `/v1/devices`)
/// and this protocol is the only thing `GatewayClient` needs from it.
///
/// Deliberately tiny and transport-shaped: the decision of *what to do* with the answer lives in
/// `EndlessSessionPolicy`, and the HTTP leg in `BridgeBotSessionPointer`, so both are testable
/// without a socket and without a device.
/// The newest message of a bot's conversation, as the bridge reads it off the host.
///
/// The gateway's own `session.list` preview is the *first* user message of a session (a title
/// stand-in), so a bot row built from it repeats what was asked days ago. This is the other end of
/// the conversation, whatever role it came from.
public struct BotConversationPreview: Hashable, Sendable {
    public let text: String
    /// `user` or `assistant`; the host stores nothing else for a message a list row should show.
    public let role: String
    public let timestamp: Double?

    public init(text: String, role: String, timestamp: Double? = nil) {
        self.text = text
        self.role = role
        self.timestamp = timestamp
    }
}

/// One round trip's worth of bot-list state: every row's third line, and how much each bot said
/// after this device last looked at it.
///
/// The two travel together on purpose. A count computed against a preview from a different moment
/// is the kind of number a user can catch being wrong — they open the bot, count two messages, and
/// the badge said three.
public struct BotPreviewFeed: Sendable, Equatable {
    public let previews: [String: BotConversationPreview]
    /// Profile name -> unread turns. Absent means zero, and zero is never sent.
    public let unread: [String: Int]

    public init(previews: [String: BotConversationPreview] = [:], unread: [String: Int] = [:]) {
        self.previews = previews
        self.unread = unread
    }

    /// Read either shape the bridge can answer with: `GET /v1/bots/previews` (previews only, older
    /// hosts) or `POST /v1/bots/previews` (previews + `unread`).
    public static func decode(_ data: Data) -> BotPreviewFeed {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return BotPreviewFeed()
        }
        var previews: [String: BotConversationPreview] = [:]
        if let rows = object["previews"] as? [String: Any] {
            for (profile, value) in rows {
                guard let row = value as? [String: Any],
                      let text = (row["text"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                      !text.isEmpty
                else { continue }
                previews[profile] = BotConversationPreview(
                    text: text,
                    role: (row["role"] as? String) ?? "assistant",
                    timestamp: row["at"] as? Double
                )
            }
        }
        var unread: [String: Int] = [:]
        if let counts = object["unread"] as? [String: Any] {
            for (profile, value) in counts {
                // JSON may hand back Int, NSNumber or Double; anything that is not a positive
                // whole number means "nothing waiting".
                let raw = (value as? Int) ?? (value as? NSNumber)?.intValue ?? Int((value as? Double) ?? 0)
                if raw > 0 { unread[profile] = raw }
            }
        }
        return BotPreviewFeed(previews: previews, unread: unread)
    }
}

/// One host bot's own binding, as `GET /v1/bots/{bot}` reports it (`duned/src/bot_admin.rs`,
/// `read_route` → `view`).
///
/// Two fields and nothing else, because only two are answers this side asks for: the model the
/// binding pins (`provider/model` or a bare name, exactly as stored) and the driver it runs. The
/// roster's row and the harness roster can both be silent about the model — the first never carries
/// one for a host bot, the second can be empty — so the binding is the only answer that cannot be
/// unknown for a bot that has a model.
public struct HostBotBinding: Sendable, Equatable {
    /// `null` when the bot was made without a model: it runs the driver's default, and the
    /// catalogue, not this field, is what names that.
    public let model: String?
    /// The harness driver id (`opencode`, `claude`, …).
    public let harness: String?

    public init(model: String?, harness: String?) {
        self.model = model
        self.harness = harness
    }
}

public protocol BotSessionPointerStore: Sendable {
    /// `GET /v1/bots/{profile}/session` — the shared stored session id, or `nil` when the bridge
    /// has none for this bot yet (unset, or a route the deployed bridge does not serve).
    func storedSessionID(for profile: String) async throws -> String?

    /// `PUT /v1/bots/{profile}/session` — publish `storedSessionID` so the other device adopts it.
    /// `nil` clears the pointer, which is what a reset means.
    func publish(storedSessionID: String?, for profile: String) async throws

    /// `GET /v1/bots/previews` — every bot's newest message, keyed by profile.
    ///
    /// Defaulted to empty so a pointer store that predates the route (or a test double) simply
    /// means "no previews from here", which sends the caller to the gateway's coarse fallback.
    func previews() async throws -> [String: BotConversationPreview]

    /// `POST /v1/bots/previews {"since": {profile: epoch}}` — the same rows, plus how many turns
    /// each bot wrote after the mark this device holds for it.
    ///
    /// Defaulted to the plain previews so a store that predates the route (or a test double) simply
    /// reports nothing unread instead of failing the list.
    func previews(since marks: [String: Double]) async throws -> BotPreviewFeed

    /// `POST /v1/bots/{profile}/purge` — delete a bot's profile on the host.
    ///
    /// The bridge archives the profile before it asks the host to remove it, so this is a real
    /// delete with a safety net, not a hide. Defaulted to a refusal: a store that predates the
    /// route must fail loudly rather than pretend a bot was deleted.
    func deleteBot(_ profile: String) async throws

    /// `POST /v1/bots/{profile}/prewarm` — open the bot's harness child **and its ACP session** on
    /// the host now, so the owner's first message of the conversation does not pay for `spawn`,
    /// `initialize` and `session/new` (measured: 12.65 s → under 5 s for the first frame).
    ///
    /// No turn runs and no prompt is sent: this is the host opening its own door early. The route
    /// is idempotent — a bot already warm, or warmed inside the idle window, answers without
    /// spawning — and refuses (409) while the bot is answering a turn.
    ///
    /// Defaulted to doing nothing: a store that predates the route has nothing to warm, and a
    /// pre-warm is a hint the app must be able to skip silently.
    func prewarm(profile: String) async throws

    /// `POST /v1/bots` — create a bot the daemon owns (a harness binding, not an engine profile).
    ///
    /// The one capability that used to exist only on the engine: a host with no engine could list
    /// its bots and never add one. Defaulted to a refusal, so a store that predates the route says
    /// so instead of the app opening a conversation with a bot that was never written.
    func createBot(name: String, persona: String?, driver: String?, model: String?) async throws -> String

    /// `PATCH /v1/bots/{profile}` — edit the persona, model or driver of a bot the daemon owns.
    ///
    /// `nil` leaves a field alone (the daemon's `PATCH` reads an absent key as no change).
    func editBot(_ profile: String, persona: String?, model: String?, driver: String?) async throws

    /// `POST /v1/bots/{profile}/state` — turn a bot off (its schedules paused) or back on.
    func setBotEnabled(_ profile: String, enabled: Bool) async throws

    /// `GET /v1/bots/disabled` — which bots are off, so the list can mark them without asking
    /// once per bot.
    func disabledBots() async throws -> Set<String>

    /// `POST /v1/bots/{profile}/ask` — one question, one synchronous answer.
    ///
    /// Defaulted to `.unreachable`: a store with no such route (an older bridge, an unpaired app)
    /// must make the balloon say "can't reach the host", never pretend it asked.
    func ask(profile: String, question: String, from: String, timeout: Double) async throws -> BotAnswer

    /// `GET /v1/models?bot=` — what the host's driver can run, and this bot's pin as `current`.
    ///
    /// The host's own answer for a bot it owns: `model.options` is the engine's, and a Dunebot host
    /// answers it `502`. Defaulted to a refusal, so a store that predates the route says why the
    /// sheet is empty instead of showing an empty list as a fact.
    func modelCatalogue(bot: String) async throws -> ModelCatalog

    /// `GET /v1/bots/{bot}/usage` — the conversation's and the bot's running totals.
    ///
    /// Defaulted to a refusal: a counter that drew `0` for a host it never asked would be trusted.
    func botUsage(bot: String) async throws -> BotUsage

    /// `GET /v1/bots/{bot}` — one bot's own binding: the model it is pinned to and the driver it
    /// runs. The same route the Model sheet's save is a `PATCH` of (`duned/src/bot_admin.rs`,
    /// `read_route` → `view`), and the only source that always names a host bot's model.
    ///
    /// Defaulted to a refusal: a store with no bridge has no binding to read, and an empty answer
    /// would be printed as "this bot has no model".
    func botBinding(bot: String) async throws -> HostBotBinding

    /// `GET`/`PUT /v1/bots/{profile}/model-settings` — the effort level and the aux/vision model.
    ///
    /// Two facts the catalogue cannot answer: how hard the model is asked to think (`agent.reasoning_effort`,
    /// where `""` is the provider's own default and `none` is thinking switched off), and which model looks
    /// at pictures when the bot's own cannot (`auxiliary.vision`, where provider `auto` inherits the main
    /// model). Both live in the profile's config on the host, so they are read and written per bot.
    func modelSettings(_ profile: String) async throws -> BotModelSettings

    /// `GET`/`PUT /v1/bots/approvals` — the approval mode applied to every bot profile.
    func approvalSettings() async throws -> ApprovalSettings
    func setApprovalMode(_ mode: ApprovalMode) async throws -> ApprovalSettings

    func setModelSettings(_ profile: String, effort: String?,
                          visionProvider: String?, visionModel: String?) async throws -> BotModelSettings

    /// `GET /v1/bots/{profile}/routines` — this bot's schedules, soonest first.
    ///
    /// Defaulted to a refusal: a store that predates the route must say so, not draw "no routines"
    /// over a bot that runs four of them every night.
    func routines(_ profile: String) async throws -> [BotRoutine]

    /// `POST /v1/bots/{profile}/routines` — create one from the New Routine form.
    func createRoutine(_ profile: String, draft: RoutineDraft) async throws -> BotRoutine

    /// `POST /v1/bots/{profile}/routines/{jobID}/state` — pause one routine, or resume it.
    func setRoutinePaused(_ profile: String, jobID: String, paused: Bool) async throws

    /// `GET /v1/routines?bot=` — the host's own scheduler, which is the truth on a Dunebot host.
    ///
    /// Separate from `routines(_:)` because `duned` answers these itself while the per-bot route
    /// above may be the engine's proxy; the caller asks here first and only falls back on
    /// `engine_only`/404 (see `AppModel`, `isHostFirstFallback`). Defaulted to the engine route so
    /// a store written before the host scheduler still compiles and behaves as it did.
    func routinesOnHost(_ profile: String) async throws -> [BotRoutine]

    /// `POST /v1/routines` — create one on the host's scheduler.
    func createRoutineOnHost(_ profile: String, draft: RoutineDraft) async throws -> BotRoutine

    /// `PATCH /v1/routines/{id}` — pause or resume one routine on the host's scheduler.
    func setRoutinePausedOnHost(_ profile: String, jobID: String, paused: Bool) async throws

    /// `DELETE /v1/routines/{id}` — remove the routine from the host's store, so the scheduler
    /// never fires it again.
    func deleteRoutine(_ profile: String, id: String) async throws

    /// `POST /v1/routines/{id}/run` — fire the routine now, once.
    func runRoutine(_ profile: String, id: String) async throws

    /// `GET /v1/bots/{profile}/memory` — the two documents this bot carries into every turn.
    func memory(_ profile: String) async throws -> BotMemory

    /// `GET /v1/bots/{profile}/memory/{name}` — one document, read fresh for the editor.
    ///
    /// Separate from `memory(_:)` because the editor opens *after* the list was drawn, and the agent may
    /// have written in between: opening the list's copy would show — and then save back — what was true
    /// a minute ago.
    func memoryDocument(_ profile: String, name: String) async throws -> BotMemoryDocument

    /// `PUT /v1/bots/{profile}/memory/{name}` — the whole document, back within its budget.
    func saveMemoryDocument(_ text: String, name: String,
                            for profile: String) async throws -> BotMemoryDocument

    /// `GET /v1/bots/{profile}/notes` — the owner's own note for this bot.
    func notes(_ profile: String) async throws -> BotNotes

    /// `PUT /v1/bots/{profile}/notes` — write the whole note back. Last write wins, on the host.
    func saveNotes(_ text: String, for profile: String) async throws -> BotNotes

    /// `GET /v1/bot-categories` — the owner's own groups, and which bot sits in which.
    ///
    /// Host state on purpose: the phone and the Mac must show the same groups, and a device that
    /// kept its own would disagree with the other one the moment either was used.
    func botCategories() async throws -> BotCategoryState

    /// `POST /v1/bot-categories` — a new group. A duplicate name is the host's refusal, not ours.
    func createBotCategory(name: String) async throws -> BotCategoryState

    /// `PATCH /v1/bot-categories/{id}` — rename a group.
    func renameBotCategory(id: String, name: String) async throws -> BotCategoryState

    /// `DELETE /v1/bot-categories/{id}` — drop a group. Its bots fall to Uncategorized; no bot is
    /// ever deleted with it.
    func deleteBotCategory(id: String) async throws -> BotCategoryState

    /// `PUT /v1/bots/{profile}/category` — put a bot in a group, or take it out with `nil`.
    func setBotCategory(profile: String, categoryID: String?) async throws -> BotCategoryState

    /// `PUT /v1/bot-categories/order` — the whole arrangement, not one swap.
    func reorderBotCategories(ids: [String]) async throws -> BotCategoryState

    /// `GET /v1/credentials/cards` — login cards waiting for the owner.
    func credentialCards() async throws -> [CredentialCard]
    /// `POST /v1/credentials/cards/{id}/answer` — what the owner typed; never echoed back.
    func answerCredentialCard(id: String, values: [String: String]) async throws
    /// `POST /v1/credentials/cards/{id}/cancel`
    func cancelCredentialCard(id: String) async throws

    /// `GET /v1/vault` — the stashed secrets by name (never by value).
    func vaultItems() async throws -> [VaultItem]
    /// `DELETE /v1/vault/{name}`
    func deleteVaultItem(name: String) async throws
    /// `PATCH /v1/vault/{name}` — rename an item and/or replace its value, in one request.
    ///
    /// `rename` is the name it should have afterwards; `value` is the replacement, or `nil` to keep the
    /// one the host holds. The reply says which half happened and never anything that was typed, which
    /// is why this returns nothing: there is no value to return and no need to invent a shape for one.
    func editVaultItem(name: String, rename: String, value: String?) async throws
    /// `POST /v1/credentials/cards` — make a card; a Vault pane makes a `store` one.
    func createCredentialCard(site: String, fields: [String], store: Bool,
                              saveAs: String?, note: String?) async throws -> CredentialCard

    /// `GET /v1/integrations` — connectable services and whether this host can connect them at all.
    func integrations() async throws -> IntegrationsState
    /// `POST /v1/integrations/{slug}/connect` — the hosted sign-in URL to open.
    func connectIntegration(slug: String, alias: String?) async throws -> String
    /// `POST /v1/integrations/{slug}/alias` — name an account so it can be told from another.
    func renameIntegration(slug: String, accountID: String, alias: String) async throws
    /// `POST /v1/integrations/{slug}/disconnect`
    func disconnectIntegration(slug: String, accountID: String?) async throws
    /// `GET /v1/integrations/{name}` — the integration's own key, as a mask and its source.
    ///
    /// `name` is `composio` or `tailscale`; these are host-level keys, not per-bot and not
    /// per-service, so the path carries no bot.
    func integrationKey(_ name: String) async throws -> IntegrationKeyState
    /// `POST /v1/integrations/{name}` — store a key. The value travels in this body and nowhere
    /// else, and the answer is the mask, never the value.
    func setIntegrationKey(_ name: String, key: String) async throws -> IntegrationKeyState
    /// `DELETE /v1/integrations/{name}` — remove the stored key (an env key is untouched).
    func deleteIntegrationKey(_ name: String) async throws -> IntegrationKeyState

    /// `GET /v1/search?q=…` — findings inside every bot's conversation, newest first.
    func searchTranscripts(_ query: String, limit: Int, offset: Int) async throws -> BotSearchPage

    /// `GET /v1/cards/{id}?session=<session id>&message=<message id>` — the card file a `::card{…}`
    /// marker names.
    ///
    /// Here rather than on a store of its own because the route is device-authenticated exactly
    /// like the rest of `/v1`, and this is where a single-use ticket is minted. A bridge that
    /// predates the route refuses with a typed `CardFetchError`, which is what the transcript draws
    /// as `Card not available`.
    func card(id: String, session: SessionID, message: String) async throws -> CardFetch

    /// `GET /v1/reactions?bot=<profile>&session=<session id>` — one conversation's reactions, keyed
    /// by the message half of ``ReactionKey``.
    ///
    /// The read that makes a reaction the owner set on one device appear on the other. A store that
    /// predates the route throws `ReactionSyncError.noBridge`, which `AppModel` reads as "keep them
    /// on this device" rather than as a failure.
    func reactions(bot: String, session: SessionID) async throws -> [String: Reaction]

    /// `PUT /v1/reactions` — set one, or clear it with `nil`. The host persists it and broadcasts
    /// the change on the app socket, so the caller does not have to.
    func setReaction(bot: String, session: SessionID, message: String,
                     emoji: String?, by: String) async throws

    /// `POST /v1/messages/delete` — retire these messages from the conversation on every device.
    ///
    /// The host refuses a turn that is running (409), closes the engine's live copy first, and then
    /// writes `active=0, compacted=0` — a soft retire, never a row gone. The reply carries the
    /// conversation's new display count. Requirements, not extension-only functions, so a call
    /// through `any BotSessionPointerStore` reaches the real implementation (see the note on `rooms`).
    func deleteMessages(bot: String, session: SessionID, messageIDs: [Int64]) async throws
        -> MessageRetireResult

    /// `POST /v1/messages/truncate` — retire this message and everything painted after it.
    ///
    /// What "edit and resend" is built on: the old ask and its answer go, then the owner's new text
    /// is sent as an ordinary turn against the same conversation.
    func truncateMessages(bot: String, session: SessionID, fromMessageID: Int64) async throws
        -> MessageRetireResult

    /// `GET /v1/bot-transfers?between=a,b` — the exchanges between two bots, oldest first.
    func botTransfers(between first: String, and second: String, limit: Int) async throws -> [BotTransfer]

    /// `GET /v1/bot-defaults` — the soul a new bot starts from, and Dunebot's own.
    func botDefaults() async throws -> BotDefaults

    /// `PUT /v1/bot-defaults/soul` — set it, or clear it with an empty text.
    func setDefaultSoul(_ text: String) async throws -> BotDefaults

    /// `GET /v1/backup` — every bot's config as one JSON document.
    func exportBackup() async throws -> Data

    func exportBackupZip() async throws -> Data

    func importPrompt() async throws -> String

    func importBackup(_ file: Data, mode: BotImportMode, dryRun: Bool) async throws -> BackupImportResult

    /// `POST /v1/backup/restore` — create what the document has and this host does not.
    func restoreBackup(_ document: Data) async throws -> BackupRestoreResult

    /// `GET /v1/files` — the host's own file store, newest first, each row already carrying its
    /// signed link. The app never builds one.
    func hostFiles(bot: String?) async throws -> [HostFile]

    /// `DELETE /v1/files/{bot}/{name}` — the bytes and the row, so the old link answers 404.
    func deleteHostFile(bot: String, name: String) async throws

    /// `POST /v1/push/register` — the relay endpoint this device's banners should go to.
    func registerPushRelay(_ url: String) async throws

    /// `POST /v1/push/presence` — which bot is on screen here.
    func reportPresence(bot: String?) async throws

    /// `POST /v1/push/test` — one banner, now.
    func sendTestPush() async throws

    /// `PUT /v1/push/icon/{bot}` — the face this bot's banners should show.
    func uploadPushIcon(bot: String, png: Data, sha256: String) async throws

    /// `GET /v1/rooms` — the group chats this host hosts.
    ///
    /// These four are protocol requirements, not free functions on an extension: a requirement that
    /// only exists in an extension is chosen statically, so a call through `any
    /// BotSessionPointerStore` would silently take the *default* and report "this host's bridge does
    /// not support" while the concrete store had a working implementation all along.
    func rooms() async throws -> [RoomSummary]

    /// `POST /v1/rooms` — open a room with 2–6 bots.
    func createRoom(name: String, members: [String]) async throws -> RoomSummary

    /// `GET /v1/rooms/{id}/log?since_seq=` — one page of a room's spoken log.
    func roomPage(_ roomID: String, since: Int?) async throws -> RoomPage

    /// `POST /v1/rooms/{id}/send` — one message; the bots it names answer.
    func sendRoomMessage(_ roomID: String, text: String) async throws

    /// The same message with files: the bridge stores them and puts their paths in the text.
    func sendRoomMessage(_ roomID: String, text: String, attachments: [RoomAttachment]) async throws

    /// `POST /v1/rooms/{id}/disband` — remove a group chat from every device.
    func disbandRoom(_ roomID: String) async throws

    /// `POST /v1/rooms/{id}/rename` — change the room's name on the host.
    func renameRoom(_ roomID: String, name: String) async throws
}

public extension BotSessionPointerStore {
    func deleteBot(_ profile: String) async throws { throw BotAdminUnavailable() }
    func setBotEnabled(_ profile: String, enabled: Bool) async throws { throw BotAdminUnavailable() }
    func disabledBots() async throws -> Set<String> { [] }
    func routines(_ profile: String) async throws -> [BotRoutine] { throw BotAdminUnavailable() }
    func routinesOnHost(_ profile: String) async throws -> [BotRoutine] { throw BotAdminUnavailable() }
    func createRoutineOnHost(_ profile: String, draft: RoutineDraft) async throws -> BotRoutine {
        throw BotAdminUnavailable()
    }
    func setRoutinePausedOnHost(_ profile: String, jobID: String, paused: Bool) async throws {
        throw BotAdminUnavailable()
    }
    func deleteRoutine(_ profile: String, id: String) async throws { throw BotAdminUnavailable() }
    func runRoutine(_ profile: String, id: String) async throws { throw BotAdminUnavailable() }
    func modelSettings(_ profile: String) async throws -> BotModelSettings { throw BotAdminUnavailable() }
    func approvalSettings() async throws -> ApprovalSettings { throw BotAdminUnavailable() }
    func setApprovalMode(_ mode: ApprovalMode) async throws -> ApprovalSettings {
        throw BotAdminUnavailable()
    }
    func setModelSettings(_ profile: String, effort: String?, visionProvider: String?,
                          visionModel: String?) async throws -> BotModelSettings {
        throw BotAdminUnavailable()
    }
    func createRoutine(_ profile: String, draft: RoutineDraft) async throws -> BotRoutine {
        throw BotAdminUnavailable()
    }
    func setRoutinePaused(_ profile: String, jobID: String, paused: Bool) async throws {
        throw BotAdminUnavailable()
    }
    func memory(_ profile: String) async throws -> BotMemory { throw BotAdminUnavailable() }
    func memoryDocument(_ profile: String, name: String) async throws -> BotMemoryDocument {
        throw BotAdminUnavailable()
    }
    func saveMemoryDocument(_ text: String, name: String,
                            for profile: String) async throws -> BotMemoryDocument {
        throw BotAdminUnavailable()
    }
    func notes(_ profile: String) async throws -> BotNotes { throw BotAdminUnavailable() }
    func saveNotes(_ text: String, for profile: String) async throws -> BotNotes { throw BotAdminUnavailable() }
    func botCategories() async throws -> BotCategoryState { throw BotAdminUnavailable() }
    func createBotCategory(name: String) async throws -> BotCategoryState { throw BotAdminUnavailable() }
    func renameBotCategory(id: String, name: String) async throws -> BotCategoryState {
        throw BotAdminUnavailable()
    }
    func deleteBotCategory(id: String) async throws -> BotCategoryState { throw BotAdminUnavailable() }
    func reorderBotCategories(ids: [String]) async throws -> BotCategoryState {
        throw BotAdminUnavailable()
    }

    func credentialCards() async throws -> [CredentialCard] {
        throw BotAdminUnavailable()
    }

    func answerCredentialCard(id: String, values: [String: String]) async throws {
        throw BotAdminUnavailable()
    }

    func cancelCredentialCard(id: String) async throws {
        throw BotAdminUnavailable()
    }

    func vaultItems() async throws -> [VaultItem] { throw BotAdminUnavailable() }
    func deleteVaultItem(name: String) async throws { throw BotAdminUnavailable() }
    func editVaultItem(name: String, rename: String, value: String?) async throws {
        throw BotAdminUnavailable()
    }
    func createCredentialCard(site: String, fields: [String], store: Bool,
                              saveAs: String?, note: String?) async throws -> CredentialCard {
        throw BotAdminUnavailable()
    }

    func integrations() async throws -> IntegrationsState {
        throw BotAdminUnavailable()
    }

    func connectIntegration(slug: String, alias: String?) async throws -> String {
        throw BotAdminUnavailable()
    }

    func integrationKeyFields(slug: String) async throws -> [IntegrationKeyField] {
        throw BotAdminUnavailable()
    }

    func connectIntegrationWithKey(slug: String, values: [String: String]) async throws {
        throw BotAdminUnavailable()
    }

    func renameIntegration(slug: String, accountID: String, alias: String) async throws {
        throw BotAdminUnavailable()
    }

    func disconnectIntegration(slug: String, accountID: String?) async throws {
        throw BotAdminUnavailable()
    }

    // The two integration keys. A store that predates these routes must say so rather than answer
    // "not set" — which would draw a save field over a key the host already holds.
    func integrationKey(_ name: String) async throws -> IntegrationKeyState {
        _ = name
        throw BotAdminUnavailable()
    }

    func setIntegrationKey(_ name: String, key: String) async throws -> IntegrationKeyState {
        _ = (name, key)
        throw BotAdminUnavailable()
    }

    func deleteIntegrationKey(_ name: String) async throws -> IntegrationKeyState {
        _ = name
        throw BotAdminUnavailable()
    }

    func setBotCategory(profile: String, categoryID: String?) async throws -> BotCategoryState {
        throw BotAdminUnavailable()
    }
    func searchTranscripts(_ query: String, limit: Int, offset: Int) async throws -> BotSearchPage {
        throw BotAdminUnavailable()
    }

    /// A store that predates the card route cannot resolve a card file. Failing with the card's own
    /// error (rather than `BotAdminUnavailable`) keeps the transcript's message to one line:
    /// `Card not available`, not an upgrade prompt over a reply.
    func card(id: String, session: SessionID, message: String) async throws -> CardFetch {
        throw CardFetchError.refused(status: 404, code: nil)
    }

    /// A store that predates the reaction route has nowhere to put one. That is the *unpaired*
    /// path, not a failure: `AppModel` keeps the device's own document and loses nothing.
    func reactions(bot: String, session: SessionID) async throws -> [String: Reaction] {
        _ = (bot, session)
        throw ReactionSyncError.noBridge
    }

    func setReaction(bot: String, session: SessionID, message: String,
                     emoji: String?, by: String) async throws {
        _ = (bot, session, message, emoji, by)
        throw ReactionSyncError.noBridge
    }

    /// A store that predates the message routes cannot retire anything. The menus never offer the
    /// verbs without a bridge, so this is the answer to a caller that asked anyway.
    func deleteMessages(bot: String, session: SessionID, messageIDs: [Int64]) async throws
        -> MessageRetireResult {
        _ = (bot, session, messageIDs)
        throw MessageRetireError.noBridge
    }

    func truncateMessages(bot: String, session: SessionID, fromMessageID: Int64) async throws
        -> MessageRetireResult {
        _ = (bot, session, fromMessageID)
        throw MessageRetireError.noBridge
    }
    func botTransfers(between first: String, and second: String, limit: Int) async throws -> [BotTransfer] {
        throw BotAdminUnavailable()
    }
    func botDefaults() async throws -> BotDefaults { throw BotAdminUnavailable() }
    func setDefaultSoul(_ text: String) async throws -> BotDefaults { throw BotAdminUnavailable() }
    func exportBackup() async throws -> Data { throw BotAdminUnavailable() }
    func exportBackupZip() async throws -> Data { throw BotAdminUnavailable() }
    func importPrompt() async throws -> String { throw BotAdminUnavailable() }
    func importBackup(_ file: Data, mode: BotImportMode, dryRun: Bool) async throws -> BackupImportResult {
        throw BotAdminUnavailable()
    }
    func restoreBackup(_ document: Data) async throws -> BackupRestoreResult {
        throw BotAdminUnavailable()
    }
    func hostFiles(bot: String?) async throws -> [HostFile] { throw BotAdminUnavailable() }
    func deleteHostFile(bot: String, name: String) async throws { throw BotAdminUnavailable() }
    func registerPushRelay(_ url: String) async throws { throw BotAdminUnavailable() }
    func reportPresence(bot: String?) async throws { throw BotAdminUnavailable() }
    func sendTestPush() async throws { throw BotAdminUnavailable() }
    func uploadPushIcon(bot: String, png: Data, sha256: String) async throws {
        throw BotAdminUnavailable()
    }
}

/// Thrown by a pointer store that has no admin routes (older bridge, test double).
public struct BotAdminUnavailable: LocalizedError {
    public init() {}
    public var errorDescription: String? {
        "This host's bridge does not support managing bots. Update the bridge on the host."
    }
}

/// A refusal from the model-settings route, in the host's own words.
///
/// The generic bridge error reads "the host refused the shared conversation (422): …", which names
/// the wrong route — and the sentence that matters is the rest of it: `` `turbo` is not an effort
/// level (one of: …) ``, or the catalogue's paragraph about a provider this host does not know. The
/// model sheet prints this under the column that was changed, so it carries only the host's sentence.
public struct BotSettingsRefusal: LocalizedError, Equatable {
    public let detail: String

    public init(detail: String) {
        self.detail = detail
    }

    public var errorDescription: String? { detail }
}


extension BotSessionPointerStore {
    public func previews() async throws -> [String: BotConversationPreview] { [:] }

    /// A store that predates the route has no child to warm. Doing nothing is the right answer: the
    /// turn path is unchanged either way, and the app must never show an error for a hint it could
    /// not give.
    public func prewarm(profile: String) async throws {
        _ = profile
    }

    /// A store that cannot create a bot on the host must not pretend it did.
    public func createBot(name: String, persona: String?, driver: String?,
                          model: String?) async throws -> String {
        _ = (name, persona, driver, model)
        throw BotAdminUnavailable()
    }

    /// A store with no catalogue route cannot answer for a driver's models.
    public func modelCatalogue(bot: String) async throws -> ModelCatalog {
        _ = bot
        throw BotAdminUnavailable()
    }

    /// A store with no usage route has no totals to report, and says so.
    public func botUsage(bot: String) async throws -> BotUsage {
        _ = bot
        throw BotAdminUnavailable()
    }

    /// A store with no `GET /v1/bots/{bot}` has no binding to read, and says so — rather than
    /// answering `model: nil`, which the pill would draw as "this bot runs nothing".
    public func botBinding(bot: String) async throws -> HostBotBinding {
        _ = bot
        throw BotAdminUnavailable()
    }

    public func editBot(_ profile: String, persona: String?, model: String?,
                        driver: String?) async throws {
        _ = (profile, persona, model, driver)
        throw BotAdminUnavailable()
    }

    public func previews(since marks: [String: Double]) async throws -> BotPreviewFeed {
        BotPreviewFeed(previews: try await previews())
    }

    /// A store that cannot ask has no bridge behind it. Saying "unreachable" is what the balloon
    /// already knows how to render; a silent `nil` would read as an empty answer.
    public func ask(profile: String, question: String,
                    from: String, timeout: Double) async throws -> BotAnswer {
        _ = (profile, question, from, timeout)
        throw BotAskError.unreachable
    }
}

/// The real pointer: one HTTP request with the device's access token (300 s, refreshed by
/// `HostCredential`) — a ticket is a socket's, not a bearer's.
///
/// Same credential shape as `VoiceService` and `BotIconService` on the app side — the caller
/// resolves *where* the bridge is and *what* ticket to present at request time, because a ticket
/// that went to a websocket (or to the previous request) is already spent and the paired host can
/// change while the client lives. Nothing is cached here, and nothing throws for a merely missing
/// value: "no pointer" is a normal answer, not an error.
public struct BridgeBotSessionPointer: BotSessionPointerStore {

    /// Everything one request needs, resolved per request.
    public typealias Endpoint = @Sendable () async throws -> (baseURL: URL, bearer: String)


enum Failure: Error, Equatable, LocalizedError {
        case noProfile
        case notHTTP
        case rejected(status: Int, detail: String?)
        case malformedResponse

        public var errorDescription: String? {
            switch self {
            case .noProfile: return "no bot was named for the shared conversation"
            case .notHTTP: return "the host's shared-conversation answer was not HTTP"
            case .rejected(let status, let detail):
                if let detail, !detail.isEmpty { return "the host refused the shared conversation (\(status)): \(detail)" }
                return "the host refused the shared conversation (\(status))"
            case .malformedResponse: return "the host's shared-conversation answer was not readable"
            }
        }
    }

    private let endpoint: Endpoint
    private let session: URLSession

    public init(endpoint: @escaping Endpoint, session: URLSession = .shared) {
        self.endpoint = endpoint
        self.session = session
    }

    public func storedSessionID(for profile: String) async throws -> String? {
        // Resolved once: a ticket is single-use, so asking the provider twice would mint a second
        // ticket that no request ever spends.
        let endpoint = try await endpoint()
        let url = try Self.url(for: profile, base: endpoint.baseURL)
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = 8
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        // An older bridge has no such route; an unset pointer may also be spelled 404. Neither is
        // an error the user should ever see — it just means "ask the local cache instead".
        if http.statusCode == 404 || http.statusCode == 204 { return nil }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        // A body this client cannot read is "no usable answer", not a failure: the pointer is an
        // optimisation, and opening a conversation must never depend on parsing it.
        guard !data.isEmpty,
              let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return nil }
        // `stored_session_id` is the contract; `session_id` is tolerated because the bridge's own
        // session rows spell it that way and a mixed deployment must not fork the conversation.
        let raw = (object["stored_session_id"] as? String) ?? (object["session_id"] as? String)
        return EndlessSessionPolicy.storedID(raw)
    }

    public func publish(storedSessionID: String?, for profile: String) async throws {
        let endpoint = try await endpoint()
        let url = try Self.url(for: profile, base: endpoint.baseURL)
        var request = URLRequest(url: url)
        request.httpMethod = "PUT"
        request.timeoutInterval = 8
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        // Explicit `null` clears the pointer; the key is always present so the bridge never has to
        // guess whether an absent field meant "leave it alone".
        let body: [String: Any] = ["stored_session_id": storedSessionID.map { $0 as Any } ?? NSNull()]
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        if storedSessionID == nil, http.statusCode == 400 || http.statusCode == 422 {
            // The deployed route has no "clear": a null is rejected rather than deleting the row
            // ("never a delete" in `bot_sessions.py`). Nothing the caller can act on — the reset
            // device keeps a local tombstone — and a bridge that learns to clear simply answers 2xx.
            return
        }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
    }

    /// `POST /v1/bots/{profile}/prewarm` — the host opens the harness early.
    ///
    /// Nothing is returned but success: the answer names the stage timings and whether the bot was
    /// already warm, and none of that changes what this app does — the point is that the *next*
    /// message is fast, not that the app learns a number. A refusal (409 while the bot answers a
    /// turn, 404 on a build without the route) throws, and the caller logs it; a pre-warm is a
    /// hint, never a dependency.
    public func prewarm(profile: String) async throws {
        let name = try Self.pathComponent(profile)
        // A child boot plus one `session/new`: long enough that a slow host must not be cut off at
        // the ordinary read timeout, short enough that an abandoned call does not outlive the tap.
        _ = try await bridgePOST("v1/bots/\(name)/prewarm", body: [:], timeout: 45)
    }

    /// `GET /v1/bots/previews` — one request for every bot's newest message.
    ///
    /// One call, not one per bot: the bridge reads each profile's message table directly, so the
    /// round trip is the only cost. A bridge without the route, or a body this client cannot read,
    /// answers empty rather than throwing — the bot list keeps its two lines instead of showing a
    /// failure over a decoration.
    public func previews() async throws -> [String: BotConversationPreview] {
        let endpoint = try await endpoint()
        let url = endpoint.baseURL
            .appendingPathComponent("v1")
            .appendingPathComponent("bots")
            .appendingPathComponent("previews")
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = 8
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        if http.statusCode == 404 || http.statusCode == 204 { return [:] }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        return BotPreviewFeed.decode(data).previews
    }

    /// `POST /v1/bots/previews` — rows plus counts, in the one round trip the list already makes.
    ///
    /// An older bridge answers 404 to the POST: fall back to its `GET` so the rows still appear and
    /// the badges simply stay empty until the host is updated.
    public func previews(since marks: [String: Double]) async throws -> BotPreviewFeed {
        let endpoint = try await endpoint()
        let url = endpoint.baseURL
            .appendingPathComponent("v1")
            .appendingPathComponent("bots")
            .appendingPathComponent("previews")
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.timeoutInterval = 8
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = try? JSONSerialization.data(withJSONObject: ["since": marks])

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        if http.statusCode == 404 || http.statusCode == 204 {
            return BotPreviewFeed(previews: try await previews())
        }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        return BotPreviewFeed.decode(data)
    }

    /// `POST /v1/bots/{profile}/purge`.
    ///
    /// A delete can take a while on the host (tombstone, multiplexer release, archive), so the
    /// request timeout is generous — and a timeout is reported as *unknown*, never as success.
    public func deleteBot(_ profile: String) async throws {
        let endpoint = try await endpoint()
        var url = endpoint.baseURL
            .appendingPathComponent("v1")
            .appendingPathComponent("bots")
            .appendingPathComponent(profile)
            .appendingPathComponent("purge")
        url = try Self.encoded(url, profile: profile)
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.timeoutInterval = 120
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = Data("{}".utf8)
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
    }

    /// `POST /v1/bots` — create a bot the daemon owns.
    ///
    /// The body is the daemon's `NewBot` (`duned/src/bot_admin.rs`): `name` plus whichever of
    /// `persona`, `harness` and `model` were named. A field that was not named is *absent*, not
    /// null, so the host applies its own default (the first installed driver, no model pin) rather
    /// than writing "" into a binding.
    ///
    /// This is the one writer of the route the routing table calls `botCreate`, and a `409`/`422`
    /// arrives as `BotEventsError.hostRefused` — the host's own sentence, which the create sheet
    /// prints verbatim.
    public func createBot(name: String, persona: String?, driver: String?,
                          model: String?) async throws -> String {
        let endpoint = try await endpoint()
        let url = endpoint.baseURL
            .appendingPathComponent("v1")
            .appendingPathComponent("bots")
        var body: [String: Any] = ["name": name]
        if let persona, !persona.isEmpty { body["persona"] = persona }
        if let driver, !driver.isEmpty { body["harness"] = driver }
        if let model, !model.isEmpty { body["model"] = model }

        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        // A create writes a binding and a home, and may probe the driver on PATH; it is not a
        // 200-ms read.
        request.timeoutInterval = 60
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            // A `409` (that name is taken) or `422` (a name/model/driver the host will not take) is
            // a sentence written for a person, and the create sheet prints it verbatim — so it is
            // the bot-lifecycle refusal, not the pointer's "shared conversation" one.
            throw BotEventsError.hostRefused(status: http.statusCode,
                                             detail: Self.detail(from: data) ?? "")
        }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let created = (object["bot"] as? String) ?? (object["name"] as? String),
              !created.isEmpty
        else { throw Failure.malformedResponse }
        return created
    }

    /// `PATCH /v1/bots/{profile}` — persona, model or driver.
    ///
    /// Only the named fields are sent: the daemon treats an absent key as "leave it alone", so
    /// sending the values this app last saw would turn a persona edit into a model change.
    public func editBot(_ profile: String, persona: String?, model: String?,
                        driver: String?) async throws {
        let endpoint = try await endpoint()
        var url = endpoint.baseURL
            .appendingPathComponent("v1")
            .appendingPathComponent("bots")
            .appendingPathComponent(profile)
        // The bot is the **last** segment here, not `<profile>/<verb>`: `encoded` replaces the last
        // two segments (it exists for `…/{profile}/purge`), so using it here built
        // `PATCH /v1/{bot}/{bot}` — a route no host has, answered 404.
        url = try Self.profileTail(url, profile: profile)
        var body: [String: Any] = [:]
        if let persona { body["persona"] = persona }
        if let model { body["model"] = model }
        if let driver { body["harness"] = driver }
        guard !body.isEmpty else { return }

        var request = URLRequest(url: url)
        request.httpMethod = "PATCH"
        request.timeoutInterval = 60
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            // The bot's own sentence: a `409` while a turn is running is worth showing, because the
            // edit really did not apply. A 404 with no body is named by route and bot instead of
            // arriving as a bare "the host refused the request (404)" that says neither.
            throw BotEventsError.hostRefused(
                status: http.statusCode,
                detail: Self.refusal(method: "PATCH", path: "/v1/bots/\(profile)",
                                     status: http.statusCode, detail: Self.detail(from: data)))
        }
    }

    /// `GET /v1/models?bot=` — the catalogue, and which entry this bot is pinned to.
    ///
    /// The decode is deliberately forgiving: `options` without `current` is a bot on the driver's
    /// default, and an entry with a missing `label` falls back to its id — the sheet can draw all
    /// three, and refusing the whole catalogue over one short field would hide the rest.
    ///
    /// `default`, `driver`, `note` and `authoritative` are read too, because they are the whole
    /// answer on a fresh host: nothing is pinned, so `current` is null and the host says what the
    /// *driver* would run instead. Dropping them left the pill with nothing to print.
    public func modelCatalogue(bot: String) async throws -> ModelCatalog {
        let escaped = bot.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? bot
        let data = try await bridgeGET("v1/models?bot=\(escaped)")
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw Failure.malformedResponse
        }
        // `default`, `driver`, `note` and `authoritative` are read too, because they are the whole
        // answer on a fresh host: nothing is pinned, so `current` is null and the host says what the
        // *driver* would run instead. One decode, shared with `GET /v1/providers/{driver}/models`.
        return ModelCatalog.decode(object)
    }

    /// `GET /v1/bots/{bot}` — the bot's own binding: its `model` and `harness`.
    ///
    /// The read the pill was missing. `GET /v1/models?bot=` answers *what the driver can run*, and
    /// on a host that has not cached a catalogue it can say nothing (or answer with `current: null`
    /// beside no `default`); the binding is the bot's own stored model, written by `POST /v1/bots`
    /// and `PATCH /v1/bots/{bot}` — the same write the Model sheet performs. An absent or empty
    /// field reads as `nil` so the caller's chain falls through to the catalogue deliberately.
    public func botBinding(bot: String) async throws -> HostBotBinding {
        let escaped = bot.addingPercentEncoding(withAllowedCharacters: URLPath.componentAllowed) ?? bot
        let data: Data
        do {
            data = try await bridgeGET("v1/bots/\(escaped)")
        } catch {
            // The host's own route, built component by component, as the rest of this file builds
            // its paths: if the joined string was refused, this is the same request spelled the
            // other way rather than a second guess at what the answer would be.
            let endpoint = try await endpoint()
            let url = endpoint.baseURL
                .appendingPathComponent("v1")
                .appendingPathComponent("bots")
                .appendingPathComponent(bot)
            var request = URLRequest(url: url)
            request.httpMethod = "GET"
            request.timeoutInterval = 20
            request.setValue("application/json", forHTTPHeaderField: "Accept")
            request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
            let (body, response) = try await session.data(for: request)
            guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
                throw error
            }
            data = body
        }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw Failure.malformedResponse
        }
        func field(_ key: String) -> String? {
            guard let text = (object[key] as? String)?
                .trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return nil }
            return text
        }
        return HostBotBinding(model: field("model"), harness: field("harness"))
    }

    /// `GET /v1/bots/{bot}/usage` — the conversation's totals, the bot's, and the newest turn.
    ///
    /// `last` is `nil` on a bot that has run no turn, which is how the counter knows to draw nothing
    /// rather than a zero.
    public func botUsage(bot: String) async throws -> BotUsage {
        let escaped = bot.addingPercentEncoding(withAllowedCharacters: URLPath.componentAllowed) ?? bot
        let data = try await bridgeGET("v1/bots/\(escaped)/usage")
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw Failure.malformedResponse
        }
        func totals(_ value: Any?) -> UsageTotals {
            let entry = value as? [String: Any] ?? [:]
            return UsageTotals(turns: entry["turns"] as? Int ?? 0,
                               inputTokens: entry["input_tokens"] as? Int ?? 0,
                               outputTokens: entry["output_tokens"] as? Int ?? 0,
                               totalTokens: entry["total_tokens"] as? Int ?? 0,
                               costUSD: (entry["cost_usd"] as? NSNumber)?.doubleValue)
        }
        let last: TurnUsageRecord? = (object["last"] as? [String: Any]).flatMap { entry in
            guard let turn = entry["turn_id"] as? String, !turn.isEmpty else { return nil }
            return TurnUsageRecord(turnID: turn,
                                   inputTokens: entry["input_tokens"] as? Int ?? 0,
                                   outputTokens: entry["output_tokens"] as? Int ?? 0,
                                   totalTokens: entry["total_tokens"] as? Int ?? 0,
                                   costUSD: (entry["cost_usd"] as? NSNumber)?.doubleValue)
        }
        return BotUsage(bot: object["bot"] as? String ?? bot,
                        conversationID: object["conversation_id"] as? String,
                        conversation: totals(object["conversation"]),
                        total: totals(object["total"]),
                        last: last,
                        // The gauge, when the host computes one: `used`/`window`, not the totals.
                        context: ContextOccupancy.decode(object["context"]))
    }

    /// The host's own sentence, prefixed with the route and the bot it was about.
    ///
    /// A refusal used to reach the owner as "the host refused the request (404)" — which names
    /// neither the route nor the bot, so there was nothing to check and nothing to report. The
    /// route here is the URL this client actually called, bot included.
    static func refusal(method: String, path: String, status: Int, detail: String?) -> String {
        let route = "\(method) \(path)"
        let sentence = detail?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !sentence.isEmpty { return "\(route): \(sentence)" }
        return "\(route) was refused (\(status)) — this host has no such route for this bot"
    }

    /// `POST /v1/bots/{profile}/state`.
    public func setBotEnabled(_ profile: String, enabled: Bool) async throws {
        let endpoint = try await endpoint()
        var url = endpoint.baseURL
            .appendingPathComponent("v1")
            .appendingPathComponent("bots")
            .appendingPathComponent(profile)
            .appendingPathComponent("state")
        url = try Self.encoded(url, profile: profile)
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.timeoutInterval = 60
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: ["enabled": enabled])

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
    }

    /// `GET /v1/bots/disabled`.
    public func disabledBots() async throws -> Set<String> {
        let endpoint = try await endpoint()
        let url = endpoint.baseURL
            .appendingPathComponent("v1")
            .appendingPathComponent("bots")
            .appendingPathComponent("disabled")
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = 8
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else { return [] }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let names = object["disabled"] as? [String]
        else { return [] }
        return Set(names)
    }

    /// `POST /v1/bots/{profile}/ask` — the pet's whole conversation model.
    ///
    /// One request with the device's access token, and a socket timeout longer than the host's own: the
    /// host holds the question until the bot's turn ends (or its timeout), and a client that gave up
    /// first would report "unreachable" about a bot that was working the whole time.
    public func ask(profile: String, question: String,
                    from: String, timeout: Double) async throws -> BotAnswer {
        let endpoint = try await endpoint()
        let url = try BotAsk.url(base: endpoint.baseURL, profile: profile)
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.timeoutInterval = timeout + 15
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = try BotAsk.body(question: question, from: from, timeout: timeout)

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw BotAskError.unreachable }
        guard (200..<300).contains(http.statusCode) else {
            // The host's `detail` is a sentence written for a person ("no conversation yet",
            // "this bot is off"); it travels unchanged. Only a body without one gets a status.
            throw BotAskError.host(Self.detail(from: data)
                                   ?? "the host refused the question (\(http.statusCode))")
        }
        guard let answer = BotAnswer.decode(data,
                                            fallbackProfile: profile,
                                            fallbackFrom: from,
                                            fallbackQuestion: question)
        else { throw BotAskError.host("the host's answer was not readable") }
        return answer
    }

    /// `GET /v1/cards/{id}?session=<session id>&message=<message id>` — one `card.v1` document.
    ///
    /// The id travels, never the marker's `file`: the route matches `^[A-Za-z0-9_-]{1,40}$` before
    /// it builds a path, which is the whole reason the client is not asked for one. The message id
    /// travels with it because the host keeps one snapshot per `(session, message, card)` — with it
    /// omitted, two messages naming one file would share the row. A refusal is kept typed —
    /// `no_such_card` and `outside_base` are different answers, and only one of them means "this bot
    /// never wrote the card".
    public func card(id: String, session sessionID: SessionID, message: String) async throws -> CardFetch {
        // Checked here as well as on the route: an id with a slash in it would reshape the path and
        // could reach a route this call never meant to touch.
        guard CardFetchError.isValidID(id) else { throw CardFetchError.badId }

        let endpoint = try await endpoint()
        let url = endpoint.baseURL
            .appendingPathComponent("v1")
            .appendingPathComponent("cards")
            .appendingPathComponent(id)
        guard var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            throw CardFetchError.unreachable("the host address is not a URL")
        }
        // `session` first, then `message`: the route reads both, and the order is the one its
        // documentation and the server's own tests use.
        components.queryItems = [URLQueryItem(name: "session", value: sessionID),
                                 URLQueryItem(name: "message", value: message)]
        guard let requestURL = components.url else {
            throw CardFetchError.unreachable("the card request could not be built")
        }

        var request = URLRequest(url: requestURL)
        request.httpMethod = "GET"
        request.timeoutInterval = 8
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")

        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else {
            throw CardFetchError.unreachable("the host's card answer was not HTTP")
        }
        guard (200..<300).contains(http.statusCode) else {
            // The route names its refusal in the body; the status alone is the fallback.
            throw CardFetchError(status: http.statusCode, body: data)
        }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let card = object["card"],
              JSONSerialization.isValidJSONObject(card),
              let cardData = try? JSONSerialization.data(withJSONObject: card)
        else {
            throw CardFetchError.unreachable("the host's card answer carried no card")
        }
        return CardFetch(card: cardData,
                         mtime: (object["mtime"] as? String) ?? "",
                         final: (object["final"] as? Bool) ?? false)
    }

    // MARK: Reactions

    /// `GET /v1/reactions?bot=<profile>&session=<session id>` — the host's copy of one
    /// conversation's reactions, keyed by the message half of `ReactionKey` (`row:41`, `live:r3`).
    ///
    /// A row whose message key is not one the host would accept, or whose emoji is missing, is
    /// dropped rather than guessed at: drawing a blank badge is worse than drawing none.
    public func reactions(bot: String, session sessionID: SessionID) async throws -> [String: Reaction] {
        let path = "v1/reactions?bot=\(Self.queryValue(bot))&session=\(Self.queryValue(sessionID))"
        let data: Data
        do {
            data = try await bridgeGET(path, timeout: 20)
        } catch Failure.rejected(let status, let detail) {
            // The one shape the caller can act on: the host answered and refused, which is not the
            // same as a host that never answered. `AppModel` keeps the badge in the second case and
            // puts it back in this one.
            throw ReactionSyncError.refused(status: status, detail: detail)
        }
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["reactions"] as? [String: Any] else {
            throw ReactionSyncError.refused(status: 502, detail: "the host sent no reactions")
        }
        var out: [String: Reaction] = [:]
        for (message, value) in rows {
            guard ReactionKey.isValidMessage(message), let reaction = Reaction.decode(value) else { continue }
            out[message] = reaction
        }
        return out
    }

    /// `PUT /v1/reactions` — set one reaction, or clear it with `nil` (an empty `emoji`, which is
    /// what the route reads as a removal).
    ///
    /// Checked here as well as on the host: a key the route would refuse is a bug in the caller, and
    /// reporting it as a refusal is better than a round trip that returns 422.
    public func setReaction(bot: String, session sessionID: SessionID, message: String,
                            emoji: String?, by: String) async throws {
        guard ReactionKey.isValidMessage(message) else {
            throw ReactionSyncError.refused(status: 422, detail: "message must start with row: or live:")
        }
        do {
            _ = try await bridgePUT("v1/reactions",
                                    body: ["bot": bot,
                                           "session": sessionID,
                                           "message": message,
                                           "emoji": emoji ?? "",
                                           "by": by],
                                    timeout: 20)
        } catch Failure.rejected(let status, let detail) {
            throw ReactionSyncError.refused(status: status, detail: detail)
        }
    }

    /// `POST /v1/messages/delete` — retire these messages from the conversation on every device.
    ///
    /// The ids are the transcript's own row ids (`TranscriptEntry.rowID`), and they are the only
    /// thing that travels: the route never accepts a path. A refusal keeps the host's own sentence,
    /// because `409 turn_running` and `404 no_such_message` ask the owner for different things.
    public func deleteMessages(bot: String, session sessionID: SessionID,
                               messageIDs: [Int64]) async throws -> MessageRetireResult {
        guard !messageIDs.isEmpty else {
            throw MessageRetireError.refused(status: 422, detail: "no message ids")
        }
        return try await retire("v1/messages/delete",
                                body: ["bot": bot, "session": sessionID, "message_ids": messageIDs])
    }

    /// `POST /v1/messages/truncate` — retire this message and everything painted after it.
    public func truncateMessages(bot: String, session sessionID: SessionID,
                                 fromMessageID: Int64) async throws -> MessageRetireResult {
        guard fromMessageID > 0 else {
            throw MessageRetireError.refused(status: 422, detail: "from_message_id must be positive")
        }
        return try await retire("v1/messages/truncate",
                                body: ["bot": bot, "session": sessionID,
                                       "from_message_id": fromMessageID])
    }

    /// Both message verbs: one POST, one decoded answer. The timeout is the resume's, because the
    /// route may have to close a live session first and that waits for the engine.
    private func retire(_ path: String, body: [String: Any]) async throws -> MessageRetireResult {
        let data: Data
        do {
            data = try await bridgePOST(path, body: body, timeout: 30)
        } catch Failure.rejected(let status, let detail) {
            throw MessageRetireError.refused(status: status, detail: detail)
        }
        guard let result = MessageRetireResult.decode(data) else {
            throw MessageRetireError.unreadable
        }
        return result
    }

    /// A query value that cannot reshape the request: everything outside the unreserved set is
    /// percent-encoded. A profile name and a session id are both simple today, but an `&` in one
    /// must not become a second parameter.
    static func queryValue(_ raw: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        return raw.addingPercentEncoding(withAllowedCharacters: allowed) ?? ""
    }

    public func approvalSettings() async throws -> ApprovalSettings {
        let data = try await bridgeGET("v1/bots/approvals", timeout: 20)
        guard let settings = ApprovalSettings.decode(data) else { throw BotAdminUnavailable() }
        return settings
    }

    public func setApprovalMode(_ mode: ApprovalMode) async throws -> ApprovalSettings {
        let data = try await bridgePUT("v1/bots/approvals", body: ["mode": mode.rawValue], timeout: 60)
        guard let settings = ApprovalSettings.decode(data) else { throw BotAdminUnavailable() }
        return settings
    }


    /// `GET /v1/bots/{profile}/model-settings`.
    public func modelSettings(_ profile: String) async throws -> BotModelSettings {
        let name = try Self.pathComponent(profile)
        let data: Data
        do {
            data = try await bridgeGET("v1/bots/\(name)/model-settings")
        } catch Failure.rejected(_, let detail) {
            throw Self.settingsRefusal(detail)
        }
        guard let settings = BotModelSettings.decode(data) else { throw BotAdminUnavailable() }
        return settings
    }

    /// `PUT /v1/bots/{profile}/model-settings` — only the fields given are sent, so one save cannot
    /// rewrite the knob beside it.
    public func setModelSettings(_ profile: String, effort: String?, visionProvider: String?,
                                 visionModel: String?) async throws -> BotModelSettings {
        let name = try Self.pathComponent(profile)
        var body: [String: Any] = [:]
        if let effort { body["effort"] = effort }
        if let visionProvider { body["vision_provider"] = visionProvider }
        if let visionModel { body["vision_model"] = visionModel }
        let data: Data
        do {
            data = try await bridgePUT("v1/bots/\(name)/model-settings", body: body)
        } catch Failure.rejected(_, let detail) {
            throw Self.settingsRefusal(detail)
        }
        guard let settings = BotModelSettings.decode(data) else { throw BotAdminUnavailable() }
        return settings
    }

    /// The host's sentence, or an honest one when it sent none. A refusal is the only failure that
    /// says *why* a setting did not stick, so it is passed through verbatim.
    static func settingsRefusal(_ detail: String?) -> BotSettingsRefusal {
        let sentence = detail?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return BotSettingsRefusal(detail: sentence.isEmpty
                                  ? "The host refused that setting and said nothing about why."
                                  : sentence)
    }

    // MARK: Routines

    /// The two refusals that mean "the host's own routine store could not answer this — try the
    /// per-bot route" (`HostRoute.routines` → `hostFallbackRoute`):
    ///
    /// * `503 engine_only` — the host points at the engine's `cron.manage` and has no engine to
    ///   answer it (an older daemon whose routines feature never left the translation);
    /// * `404` — a daemon older than the host store itself.
    ///
    /// Every other failure is the host's own answer and travels unchanged: a transport error is
    /// not a routing question, and asking a different route of the same host cannot help it.
    static func isHostFirstFallback(_ error: Error) -> Bool {
        if error is EngineOnlyRefusal { return true }
        if case .rejected(let status, _)? = error as? Failure, status == 404 { return true }
        return false
    }

    /// `GET /v1/routines?bot={name}` — the host's own scheduler, one bot's rows, with the per-bot
    /// route as the fallback (`HostRoute.routines`: host first, `engine_only`/404 only). A caller
    /// routes by bot — `AppModel.routines(for:)` asks the table — so an engine bot's schedules
    /// come from `routinesOnEngine` and never touch this host-first pair.
    public func routinesOnHost(_ profile: String) async throws -> [BotRoutine] {
        let name = try Self.pathComponent(profile)
        do {
            let data = try await bridgeGET("v1/routines?bot=\(name)", timeout: 20)
            return BotRoutine.decodeList(data)
        } catch {
            guard Self.isHostFirstFallback(error) else { throw error }
            return try await routines(profile)
        }
    }

    /// `POST /v1/routines` — create on the host's store, per-bot proxy as the fallback.
    ///
    /// The draft is validated in the app as well, but the route decides: a caller that builds its
    /// own body gets the same refusal, and the message is the one the form shows. The host body
    /// carries `bot`; the engine proxy infers the bot from its path, so the fallback sends the
    /// form's own body untouched.
    public func createRoutineOnHost(_ profile: String, draft: RoutineDraft) async throws -> BotRoutine {
        let name = try Self.pathComponent(profile)
        var hostBody = draft.payload()
        hostBody["bot"] = name
        do {
            let data = try await bridgePOST("v1/routines", body: hostBody, timeout: 60)
            guard let routine = BotRoutine.decodeOne(data) else {
                throw BotAdminUnavailable()
            }
            return routine
        } catch {
            guard Self.isHostFirstFallback(error) else { throw error }
            return try await createRoutine(profile, draft: draft)
        }
    }

    /// Pause or resume on the host's store — `PATCH /v1/routines/{id}`, whose `enabled` is the
    /// switch the sheet draws. The per-bot fallback is the engine proxy's own state route.
    public func setRoutinePausedOnHost(_ profile: String, jobID: String, paused: Bool) async throws {
        let job = try Self.pathComponent(jobID)
        do {
            _ = try await bridgePATCH("v1/routines/\(job)",
                                      body: ["enabled": !paused], timeout: 60)
        } catch {
            guard Self.isHostFirstFallback(error) else { throw error }
            try await setRoutinePaused(profile, jobID: jobID, paused: paused)
        }
    }

    /// `DELETE /v1/routines/{id}` — gone from the host's store, so the scheduler never fires it
    /// again. The fallback (`DELETE /v1/bots/{name}/routines/{job}`) removes it from the engine's
    /// cron, so this one verb serves both kinds of bot: the host store answers 404 for an id it
    /// does not hold, and the fallback takes it from there.
    public func deleteRoutine(_ profile: String, id: String) async throws {
        let name = try Self.pathComponent(profile)
        let job = try Self.pathComponent(id)
        do {
            _ = try await bridgeDELETE("v1/routines/\(job)", timeout: 60)
        } catch {
            guard Self.isHostFirstFallback(error) else { throw error }
            _ = try await bridgeDELETE("v1/bots/\(name)/routines/\(job)", timeout: 60)
        }
    }

    /// `POST /v1/routines/{id}/run` — fire the routine now, once, on the host's own scheduler.
    /// The host answers `202` when the turn is running and `409` with its sentence when the bot or
    /// the routine is already firing; the result lands in the routine's `last_result`, which the
    /// list reads.
    public func runRoutine(_ profile: String, id: String) async throws {
        let job = try Self.pathComponent(id)
        _ = try await bridgePOST("v1/routines/\(job)/run", body: [:], timeout: 60)
    }

    // MARK: Routines on the engine's cron (the per-bot proxy, unchanged)

    /// `GET /v1/bots/{profile}/routines` — the engine's `cron.manage`, through the bridge's
    /// per-bot proxy. This is the *engine* spelling: `AppModel.routines(for:)` asks the table, and
    /// an engine-served bot reads its schedules here, exactly as it always has. The host store's
    /// fallback (see `routinesOnHost`) lands here too.
    public func routines(_ profile: String) async throws -> [BotRoutine] {
        let name = try Self.pathComponent(profile)
        let data = try await bridgeGET("v1/bots/\(name)/routines", timeout: 20)
        return BotRoutine.decodeList(data)
    }

    /// `POST /v1/bots/{profile}/routines`.
    public func createRoutine(_ profile: String, draft: RoutineDraft) async throws -> BotRoutine {
        let name = try Self.pathComponent(profile)
        let data = try await bridgePOST("v1/bots/\(name)/routines",
                                        body: draft.payload(), timeout: 60)
        guard let routine = BotRoutine.decodeOne(data) else {
            throw BotAdminUnavailable()
        }
        return routine
    }

    /// `POST /v1/bots/{profile}/routines/{jobID}/state`.
    ///
    /// The job id is host data used as a path segment, so it is escaped exactly like a profile name:
    /// an id that carried a slash would otherwise reshape the request.
    public func setRoutinePaused(_ profile: String, jobID: String, paused: Bool) async throws {
        let name = try Self.pathComponent(profile)
        let job = try Self.pathComponent(jobID)
        _ = try await bridgePOST("v1/bots/\(name)/routines/\(job)/state",
                                 body: ["paused": paused], timeout: 60)
    }

    /// `GET /v1/bots/{profile}/memory`.
    ///
    /// A document the host could not read is *not* an error here: the payload carries the reason per
    /// document, so one unreadable file does not hide the other. Only a payload that is not a memory
    /// answer at all fails.
    public func memory(_ profile: String) async throws -> BotMemory {
        let name = try Self.pathComponent(profile)
        let data = try await bridgeGET("v1/bots/\(name)/memory", timeout: 20)
        guard let memory = BotMemory.decode(data) else {
            throw Failure.rejected(status: 502, detail: "the host sent no memory")
        }
        return memory
    }

    /// `GET /v1/bots/{profile}/memory/{name}`.
    ///
    /// The document name is checked against the same allow-list the host enforces before a request is
    /// built: a name that is not `MEMORY.md` or `USER.md` could only ever be answered with a 422, so
    /// sending it would be a request this app already knows is impossible.
    public func memoryDocument(_ profile: String, name: String) async throws -> BotMemoryDocument {
        let bot = try Self.pathComponent(profile)
        let document = try Self.pathComponent(try Self.memoryName(name))
        let data = try await bridgeGET("v1/bots/\(bot)/memory/\(document)", timeout: 20)
        guard let doc = BotMemoryDocument.decode(data) else {
            throw Failure.rejected(status: 502, detail: "the host sent no memory document")
        }
        return doc
    }

    /// `PUT /v1/bots/{profile}/memory/{name}` — whole document, whole replacement.
    public func saveMemoryDocument(_ text: String, name: String,
                                   for profile: String) async throws -> BotMemoryDocument {
        let bot = try Self.pathComponent(profile)
        let document = try Self.pathComponent(try Self.memoryName(name))
        let data = try await bridgePUT("v1/bots/\(bot)/memory/\(document)",
                                       body: ["text": text], timeout: 20)
        guard let doc = BotMemoryDocument.decode(data) else {
            throw Failure.rejected(status: 502, detail: "the host sent no memory document")
        }
        return doc
    }

    /// The two names a bot's memory consists of, or a refusal naming them.
    static func memoryName(_ name: String) throws -> String {
        guard BotMemoryDocument.isAllowedName(name) else {
            throw Failure.rejected(
                status: 422,
                detail: "a memory document is \(BotMemoryDocument.allowedNames.joined(separator: " or "))"
            )
        }
        return name
    }

    public func notes(_ profile: String) async throws -> BotNotes {
        let name = try Self.pathComponent(profile)
        let data = try await bridgeGET("v1/bots/\(name)/notes", timeout: 20)
        guard let notes = decodeNotes(data) else {
            throw Failure.rejected(status: 502, detail: "the host sent no note")
        }
        return notes
    }

    public func saveNotes(_ text: String, for profile: String) async throws -> BotNotes {
        let name = try Self.pathComponent(profile)
        let data = try await bridgePUT("v1/bots/\(name)/notes",
                                       body: ["text": text], timeout: 20)
        guard let notes = decodeNotes(data) else {
            throw Failure.rejected(status: 502, detail: "the host sent no note")
        }
        return notes
    }

    public func registerPushRelay(_ url: String) async throws {
        _ = try await bridgePOST("v1/push/register", body: ["url": url], timeout: 20)
    }

    // MARK: Categories

    /// `GET /v1/bot-categories`.
    public func botCategories() async throws -> BotCategoryState {
        try BotCategoryState.decode(try await bridgeGET("v1/bot-categories", timeout: 20))
    }

    /// `POST /v1/bot-categories` — the host answers with the whole document, assignments included,
    /// so one call is enough to redraw the list.
    public func createBotCategory(name: String) async throws -> BotCategoryState {
        try BotCategoryState.decode(try await bridgePOST("v1/bot-categories",
                                                         body: ["name": name], timeout: 20))
    }

    public func renameBotCategory(id: String, name: String) async throws -> BotCategoryState {
        let category = try Self.pathComponent(id)
        return try BotCategoryState.decode(try await bridgePATCH("v1/bot-categories/\(category)",
                                                                 body: ["name": name], timeout: 20))
    }

    public func deleteBotCategory(id: String) async throws -> BotCategoryState {
        let category = try Self.pathComponent(id)
        return try BotCategoryState.decode(try await bridgeDELETE("v1/bot-categories/\(category)",
                                                                  timeout: 20))
    }

    /// `PUT /v1/bots/{profile}/category` — `category_id: null` means Uncategorized.
    public func setBotCategory(profile: String, categoryID: String?) async throws -> BotCategoryState {
        let name = try Self.pathComponent(profile)
        let body: [String: Any] = ["category_id": categoryID ?? NSNull()]
        return try BotCategoryState.decode(try await bridgePUT("v1/bots/\(name)/category",
                                                               body: body, timeout: 20))
    }

    /// `PUT /v1/bot-categories/order` — the arrangement, sent whole.
    ///
    /// Sending the arrangement rather than "move X up" is what keeps two devices from fighting: a
    /// swap computed from a document the other device already changed would move the wrong group,
    /// while an arrangement can only replace an arrangement.
    public func reorderBotCategories(ids: [String]) async throws -> BotCategoryState {
        try BotCategoryState.decode(try await bridgePUT("v1/bot-categories/order",
                                                        body: ["ids": ids], timeout: 20))
    }

    /// `GET /v1/credentials/cards` — the cards waiting for the owner, and nothing about their answers.
    public func credentialCards() async throws -> [CredentialCard] {
        try CredentialCard.list(from: try await bridgeGET("v1/credentials/cards", timeout: 20))
    }

    /// `POST /v1/credentials/cards/{id}/answer`. The reply says only that it was accepted.
    public func answerCredentialCard(id: String, values: [String: String]) async throws {
        let card = try Self.pathComponent(id)
        _ = try await bridgePOST("v1/credentials/cards/\(card)/answer",
                                 body: ["values": values], timeout: 20)
    }

    /// `POST /v1/credentials/cards/{id}/cancel`. Always obeyed.
    public func cancelCredentialCard(id: String) async throws {
        let card = try Self.pathComponent(id)
        _ = try await bridgePOST("v1/credentials/cards/\(card)/cancel", body: [:], timeout: 20)
    }

    /// `GET /v1/vault` — names, labels, dates; nothing that was typed. A body that is not a vault
    /// listing throws rather than reading as an empty vault.
    public func vaultItems() async throws -> [VaultItem] {
        try VaultItem.list(from: try await bridgeGET("v1/vault", timeout: 20))
    }

    /// `DELETE /v1/vault/{name}`. The name may hold one `/`, which `pathComponent` percent-encodes;
    /// a name the host does not have comes back as a rejection, not a quiet success.
    public func deleteVaultItem(name: String) async throws {
        let item = try Self.pathComponent(name)
        _ = try await bridgeDELETE("v1/vault/\(item)", timeout: 20)
    }

    /// `PATCH /v1/vault/{name}` — the item's new name, and a replacement value when there is one.
    ///
    /// One request for both halves, because the host writes them in one transaction: a rename cannot
    /// land without the value it came with. An absent `value` is not sent at all rather than sent empty,
    /// so "leave it as it is" is expressible on the wire and distinguishable from a client bug.
    public func editVaultItem(name: String, rename: String, value: String?) async throws {
        let item = try Self.pathComponent(name)
        var body: [String: Any] = ["rename": rename]
        if let value, !value.isEmpty {
            body["value"] = value
        }
        _ = try await bridgePATCH("v1/vault/\(item)", body: body, timeout: 20)
    }

    /// `POST /v1/credentials/cards`. Only the words a card needs are sent; the value is answered later,
    /// by the owner, into the card this returns.
    public func createCredentialCard(site: String, fields: [String], store: Bool,
                                     saveAs: String?, note: String?) async throws -> CredentialCard {
        var body: [String: Any] = [
            "kind": "secret",
            "site": site,
            "fields": fields,
            "store": store,
        ]
        if let saveAs, !saveAs.isEmpty { body["save_as"] = saveAs }
        if let note, !note.isEmpty { body["note"] = note }
        let data = try await bridgePOST("v1/credentials/cards", body: body, timeout: 20)
        return try JSONDecoder().decode(CredentialCard.self, from: data)
    }

    /// `GET /v1/integrations`. The key that makes these work never travels — only the state does.
    public func integrations() async throws -> IntegrationsState {
        try IntegrationsState.from(try await bridgeGET("v1/integrations", timeout: 20))
    }

    /// `GET /v1/integrations/{name}` — one integration key as the host sees it: a mask, the source
    /// in force and the file it would be written to. No value, on any answer.
    public func integrationKey(_ name: String) async throws -> IntegrationKeyState {
        let clean = try Self.integrationName(name)
        return try IntegrationKeyState.from(
            try await bridgeGET("v1/integrations/\(clean)", timeout: 20))
    }

    /// `POST /v1/integrations/{name}` — store the key the owner typed.
    ///
    /// The body is `{"key": …}` and nothing else: not a URL, not a header, not a log line. The
    /// answer is the host's mask and source, which is what the card redraws from.
    public func setIntegrationKey(_ name: String, key: String) async throws -> IntegrationKeyState {
        let clean = try Self.integrationName(name)
        let value = key.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty else {
            throw Failure.rejected(status: 422, detail: "a key is required")
        }
        let data = try await bridgePOST("v1/integrations/\(clean)", body: ["key": value], timeout: 30)
        return try IntegrationKeyState.from(data)
    }

    /// `DELETE /v1/integrations/{name}` — remove the stored key. An environment key is a different
    /// layer and is left alone, which is why the answer's `source` may still say `environment`.
    public func deleteIntegrationKey(_ name: String) async throws -> IntegrationKeyState {
        let clean = try Self.integrationName(name)
        return try IntegrationKeyState.from(
            try await bridgeDELETE("v1/integrations/\(clean)", timeout: 20))
    }

    /// The two integration ids the host serves, or the refusal for anything else. The path is built
    /// from this and the host validates it again — this is not the check, the route is.
    private static func integrationName(_ name: String) throws -> String {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard clean == "composio" || clean == "tailscale" else {
            throw Failure.rejected(status: 422, detail: "this host has no such integration")
        }
        return clean
    }

    /// `POST /v1/integrations/{slug}/connect`. Returns the hosted page the app opens in a browser.
    public func connectIntegration(slug: String, alias: String?) async throws -> String {
        let name = try Self.pathComponent(slug)
        var body: [String: Any] = [:]
        if let alias, !alias.isEmpty { body["alias"] = alias }
        let data = try await bridgePOST("v1/integrations/\(name)/connect", body: body, timeout: 40)
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let url = root["url"] as? String, !url.isEmpty else {
            throw BotAdminUnavailable()
        }
        return url
    }

    /// `GET /v1/integrations/{slug}/key-fields` — what this service asks for, per Composio.
    public func integrationKeyFields(slug: String) async throws -> [IntegrationKeyField] {
        let name = try Self.pathComponent(slug)
        let data = try await bridgeGET("v1/integrations/\(name)/key-fields", timeout: 30)
        return try JSONDecoder().decode(IntegrationKeyFields.self, from: data).fields
    }

    /// `POST /v1/integrations/{slug}/key-connect` — the key goes to the host and on to Composio, nowhere else.
    ///
    /// Nothing comes back but an acknowledgement: the value is not echoed, so it cannot be read out of a reply or
    /// a log on the way home.
    public func connectIntegrationWithKey(slug: String, values: [String: String]) async throws {
        let name = try Self.pathComponent(slug)
        _ = try await bridgePOST("v1/integrations/\(name)/key-connect", body: ["values": values], timeout: 60)
    }

    /// `POST /v1/integrations/{slug}/alias` — give an account a name the owner recognises.
    public func renameIntegration(slug: String, accountID: String, alias: String) async throws {
        let name = try Self.pathComponent(slug)
        _ = try await bridgePOST("v1/integrations/\(name)/alias",
                                 body: ["account_id": accountID, "alias": alias], timeout: 30)
    }

    /// `POST /v1/integrations/{slug}/disconnect`. Named by account: with two Gmails, "gmail" is ambiguous.
    public func disconnectIntegration(slug: String, accountID: String?) async throws {
        let name = try Self.pathComponent(slug)
        var body: [String: Any] = [:]
        if let accountID { body["account_id"] = accountID }
        _ = try await bridgePOST("v1/integrations/\(name)/disconnect", body: body, timeout: 30)
    }

    /// `GET /v1/search` — a query goes on the wire percent-encoded: a phrase with a `&` or a `#`
    /// in it must search for that phrase, not reshape the request.
    public func searchTranscripts(_ query: String, limit: Int = 50, offset: Int = 0) async throws -> BotSearchPage {
        let encoded = query.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? ""
        let path = "v1/search?q=\(encoded)&limit=\(limit)&offset=\(offset)"
        return try BotSearchPage.decode(try await bridgeGET(path, timeout: 20))
    }

    /// `GET /v1/bot-transfers` — the pair's exchanges, both directions.
    public func botTransfers(between first: String, and second: String, limit: Int = 100) async throws -> [BotTransfer] {
        let a = try Self.pathComponent(first)
        let b = try Self.pathComponent(second)
        let data = try await bridgeGET("v1/bot-transfers?between=\(a),\(b)&limit=\(limit)", timeout: 20)
        return try BotTransfer.decodeList(data)
    }

    /// `GET /v1/bot-defaults`.
    public func botDefaults() async throws -> BotDefaults {
        try BotDefaults.decode(try await bridgeGET("v1/bot-defaults"))
    }

    /// `PUT /v1/bot-defaults/soul`. An empty text is the reset, and it is the same call on purpose.
    public func setDefaultSoul(_ text: String) async throws -> BotDefaults {
        try BotDefaults.decode(try await bridgePUT("v1/bot-defaults/soul", body: ["text": text]))
    }

    /// `GET /v1/backup` — handed back as bytes: the app writes it as a file, and does not need to
    /// understand the document to keep it.
    public func exportBackup() async throws -> Data {
        try await bridgeGET("v1/backup", timeout: 120)
    }

    /// `POST /v1/backup/restore` — the document goes back exactly as it came out of the file.
    public func exportBackupZip() async throws -> Data {
        try await bridgeGET("v1/backup.zip", timeout: 180)
    }

    /// The prompt lives on the host: the schema and this text change together, and an app built before a schema
    /// change should not hand out a prompt describing a format the host no longer reads.
    public func importPrompt() async throws -> String {
        let data = try await bridgeGET("v1/backup/import-prompt", timeout: 30)
        guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let prompt = object["prompt"] as? String, !prompt.isEmpty else {
            throw Failure.malformedResponse
        }
        return prompt
    }

    /// The file goes up as-is: a zip is not base64-inflated on the way, and the host reads what was saved.
    public func importBackup(_ file: Data, mode: BotImportMode, dryRun: Bool) async throws -> BackupImportResult {
        let query = "?mode=\(mode.rawValue)&dry_run=\(dryRun ? 1 : 0)"
        let data = try await bridgeSend("v1/backup/import\(query)", method: "POST", body: file,
                                         contentType: "application/zip", timeout: 300)
        return try BackupImportResult.decode(data)
    }

    public func restoreBackup(_ document: Data) async throws -> BackupRestoreResult {
        guard let object = try JSONSerialization.jsonObject(with: document) as? [String: Any] else {
            throw Failure.malformedResponse
        }
        return try BackupRestoreResult.decode(
            try await bridgePOST("v1/backup/restore", body: object, timeout: 180))
    }

    /// `GET /v1/files` — the host's file store. The link in each row is minted by the host for the
    /// origin this request came from, so the app never builds (and never guesses) one.
    public func hostFiles(bot: String? = nil) async throws -> [HostFile] {
        var path = "v1/files"
        if let bot, let quoted = bot.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) {
            path += "?bot=\(quoted)"
        }
        return try HostFilesPage.decode(try await bridgeGET(path)).files
    }

    /// `DELETE /v1/files/{bot}/{name}`. The name is the stored one, exactly as listed.
    public func deleteHostFile(bot: String, name: String) async throws {
        let segment = CharacterSet.urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))
        let b = bot.addingPercentEncoding(withAllowedCharacters: segment) ?? bot
        let n = name.addingPercentEncoding(withAllowedCharacters: segment) ?? name
        _ = try await bridgeDELETE("v1/files/\(b)/\(n)")
    }

    public func reportPresence(bot: String?) async throws {
        _ = try await bridgePOST("v1/push/presence", body: ["bot": bot ?? NSNull()], timeout: 15)
    }

    public func sendTestPush() async throws {
        _ = try await bridgePOST("v1/push/test", body: [:], timeout: 20)
    }

    public func uploadPushIcon(bot: String, png: Data, sha256: String) async throws {
        // Base64 in JSON rather than multipart: the bridge wants the bytes and a hash, and neither
        // side then needs an encoder it does not already have.
        _ = try await bridgePUT("v1/push/icon/\(bot)",
                                body: ["png": png.base64EncodedString(), "sha256": sha256],
                                timeout: 30)
    }

    private func decodeNotes(_ data: Data) -> BotNotes? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return nil
        }
        return BotNotes.decode(object)
    }

    /// One path segment from host data: non-empty, and never able to escape onto another path.
    private static func pathComponent(_ value: String) throws -> String {
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              let escaped = trimmed.addingPercentEncoding(withAllowedCharacters: URLPath.componentAllowed)
        else { throw Failure.noProfile }
        return escaped
    }

    /// Replace the **last** path segment with the escaped bot name (`…/v1/bots/<bot>`, no verb).
    ///
    /// The sibling of `encoded`, which replaces the last *two* segments and so only fits a route
    /// that ends in `<profile>/<verb>`. Using that one for `PATCH /v1/bots/{bot}` produced
    /// `/v1/<bot>/<bot>` and a 404 the owner saw as "the host refused the request (404)".
    private static func profileTail(_ url: URL, profile: String) throws -> URL {
        guard let escaped = profile.addingPercentEncoding(withAllowedCharacters: URLPath.componentAllowed),
              var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            throw Failure.noProfile
        }
        var parts = components.path
            .split(separator: "/", omittingEmptySubsequences: false)
            .map(String.init)
        guard let last = parts.last, !last.isEmpty else { throw Failure.noProfile }
        parts[parts.count - 1] = escaped
        components.path = parts.joined(separator: "/")
        guard let rebuilt = components.url else { throw Failure.noProfile }
        return rebuilt
    }

    /// Percent-encode the profile segment of a `<profile>/<verb>` tail: the path is built from a
    /// name the user typed, and this replaces the last **two** segments.
    private static func encoded(_ url: URL, profile: String) throws -> URL {
        guard let escaped = profile.addingPercentEncoding(withAllowedCharacters: URLPath.componentAllowed),
              var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            throw Failure.noProfile
        }
        // Replace the final two segments (`<profile>/<verb>`) with the escaped name.
        let parts = components.path.split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count >= 3 else { throw Failure.noProfile }
        components.path = "/" + parts.dropLast(2).joined(separator: "/").split(separator: "/").joined(separator: "/")
            + "/" + escaped + "/" + (parts.last.map(String.init) ?? "")
        guard let rebuilt = components.url else { throw Failure.noProfile }
        return rebuilt
    }

    // MARK: Generic bridge calls

    /// One authenticated GET against the bridge. Internal, because the room routes live in their
    /// own file and a ticket must still be minted *after* the endpoint is resolved.
    func bridgeGET(_ path: String, timeout: TimeInterval = 20) async throws -> Data {
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.bridgeURL(endpoint.baseURL, path))
        request.httpMethod = "GET"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        return data
    }

    /// One authenticated PUT against the bridge, JSON in and JSON out. A note is *replaced*, so
    /// PUT rather than POST: the host takes the whole text and does not append.
    func bridgePUT(_ path: String, body: [String: Any], timeout: TimeInterval = 20) async throws -> Data {
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.bridgeURL(endpoint.baseURL, path))
        request.httpMethod = "PUT"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        return data
    }

    /// One authenticated POST against the bridge, JSON in and JSON out.
    /// POST a body that is not JSON — a zip, a picture — without wrapping it in a JSON envelope.
    func bridgeSend(_ path: String, method: String, body: Data, contentType: String,
                    timeout: TimeInterval = 60) async throws -> Data {
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.bridgeURL(endpoint.baseURL, path))
        request.httpMethod = method
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue(contentType, forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = body
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        return data
    }

    func bridgePOST(_ path: String, body: [String: Any], timeout: TimeInterval = 60) async throws -> Data {
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.bridgeURL(endpoint.baseURL, path))
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        return data
    }

    /// One authenticated PATCH against the bridge, JSON in and JSON out. A rename is a partial
    /// update of one field, which is what PATCH is for.
    func bridgePATCH(_ path: String, body: [String: Any], timeout: TimeInterval = 20) async throws -> Data {
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.bridgeURL(endpoint.baseURL, path))
        request.httpMethod = "PATCH"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        return data
    }

    /// One authenticated DELETE. The host answers with the document it left behind, so the caller
    /// can redraw from the answer instead of guessing what a deletion did.
    func bridgeDELETE(_ path: String, timeout: TimeInterval = 20) async throws -> Data {
        let endpoint = try await endpoint()
        var request = URLRequest(url: Self.bridgeURL(endpoint.baseURL, path))
        request.httpMethod = "DELETE"
        request.timeoutInterval = timeout
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("Bearer \(endpoint.bearer)", forHTTPHeaderField: "Authorization")
        let (data, response) = try await session.data(for: request)
        guard let http = response as? HTTPURLResponse else { throw Failure.notHTTP }
        guard (200..<300).contains(http.statusCode) else {
            throw Self.refusal(status: http.statusCode, data: data)
        }
        return data
    }

    /// `/v1/rooms/<id>/log?since_seq=12` appended to whatever base the endpoint gives.
    static func bridgeURL(_ base: URL, _ path: String) -> URL {
        let trimmed = path.hasPrefix("/") ? String(path.dropFirst()) : path
        // **One slash between the base and the path, always.** A base that already ends in `/`
        // produced `https://host//v1/bots/{bot}`, and the host's router answers that with 404 —
        // which the pill read as "this bot has no model" and the composer drew as `Model`. Nothing
        // about a doubled slash is legal or useful, so it is removed rather than passed on.
        var root = base.absoluteString
        while root.hasSuffix("/") { root.removeLast() }
        guard let url = URL(string: root + "/" + trimmed) else { return base }
        return url
    }

    // MARK: Plumbing

    private static func url(for profile: String, base: URL) throws -> URL {
        let name = profile.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { throw Failure.noProfile }
        // Component by component, so a profile with a space or a slash is percent-encoded rather
        // than reshaping the path.
        return base
            .appendingPathComponent("v1")
            .appendingPathComponent("bots")
            .appendingPathComponent(name)
            .appendingPathComponent("session")
    }

    private static func detail(from data: Data) -> String? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return nil }
        return object["detail"] as? String
    }

    /// One refused bridge answer, as the error the caller should see.
    ///
    /// `503 engine_only` is the one refusal that is **not** a failure: the route is the engine's
    /// (`cron.manage` for routines) and this host has no engine answering, so nothing the person did
    /// was wrong and retrying cannot help. It becomes `EngineOnlyRefusal`, whose sentence the sheet
    /// prints where the list would be. Everything else stays `Failure.rejected`, which carries the
    /// status and the host's detail as it always has.
    static func refusal(status: Int, data: Data) -> Error {
        if status == 503,
           let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           (object["code"] as? String) == "engine_only" {
            let sentence = ((object["detail"] as? String) ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if !sentence.isEmpty { return EngineOnlyRefusal(sentence: sentence) }
        }
        return Failure.rejected(status: status, detail: detail(from: data))
    }
}

// MARK: - What to do with the answer

/// What the bridge said about this bot's conversation.
public enum EndlessSessionPointerState: Equatable, Sendable {
    /// The bridge answered with an id. It is authoritative — the other device may be on it now.
    case value(SessionID)
    /// The bridge answered, and has no id for this bot yet.
    case absent
    /// The bridge could not be asked (offline, no route, unreadable answer). Not an error the user
    /// sees: the local cache answers instead and nothing is published, so a read we could not
    /// trust never overwrites the other device's pointer.
    case unavailable
}

/// The decision `AppModel.endlessSession(for:)` carries out.
public struct EndlessSessionPlan: Equatable, Sendable {

    public enum Step: Equatable, Sendable {
        /// Resume this stored id (never a runtime id — see the design note §5.6).
        case resume(SessionID)
        /// Mint a new conversation.
        case create
    }

    public enum Origin: Equatable, Sendable {
        /// The bridge's pointer.
        case host
        /// This device's `UserDefaults` cache.
        case local
        /// Neither: the conversation is about to be created.
        case none
    }

    public let step: Step
    public let origin: Origin
    /// Whether the resulting stored id must be written back to the bridge, so the other device
    /// adopts it on its next open.
    public let publish: Bool

    public init(step: Step, origin: Origin, publish: Bool) {
        self.step = step
        self.origin = origin
        self.publish = publish
    }

    public var resumedID: SessionID? {
        if case .resume(let id) = step { return id }
        return nil
    }
}

/// Which stored session to open, given the bridge's pointer and this device's cache.
///
/// The rules, in the order they matter:
///
/// 1. **Host wins.** A value the bridge holds is the shared answer; a stale local key is replaced.
/// 2. **Local is the fallback.** With no host value (or an unaskable host) the last id this device
///    used still opens — that is what keeps the app working offline and on an older bridge.
/// 3. **Publish what the host does not know.** After a create, and after a local id was adopted
///    because the bridge answered "nothing", the result is written back so the other device
///    converges. Nothing is published when the host supplied the id (it already knows) nor when
///    the read failed (that value may exist and must not be clobbered).
public enum EndlessSessionPolicy {

    /// A usable stored id, or `nil` for anything a resume could not be trusted with.
    ///
    /// The host's stored keys look like `20261106_165329_293f4b`; a trimmed, non-empty token of
    /// path-safe characters is the whole contract. Empty strings, whitespace, embedded newlines,
    /// path separators and absurdly long values are treated as "no pointer" rather than passed
    /// through to `session.resume` — a malformed answer must degrade to the local cache, never
    /// break the open.
    public static func storedID(_ raw: String?) -> SessionID? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (3...128).contains(trimmed.count) else { return nil }
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "_-."))
        guard trimmed.unicodeScalars.allSatisfy(allowed.contains) else { return nil }
        guard !trimmed.hasPrefix(".") else { return nil }
        return trimmed
    }

    public static func plan(host: EndlessSessionPointerState, local: String?) -> EndlessSessionPlan {
        let localID = storedID(local)

        switch host {
        case .value(let raw):
            guard let id = storedID(raw) else {
                // The bridge answered with something unusable; fall through to the same rules as
                // "no value", including publishing whatever we end up on so it is repaired.
                return planWithoutHost(localID)
            }
            return EndlessSessionPlan(step: .resume(id), origin: .host, publish: false)

        case .absent:
            return planWithoutHost(localID)

        case .unavailable:
            // Fail open: the local id still opens the conversation, but a read we could not
            // trust must not overwrite a pointer that may exist.
            if let localID {
                return EndlessSessionPlan(step: .resume(localID), origin: .local, publish: false)
            }
            return EndlessSessionPlan(step: .create, origin: .none, publish: true)
        }
    }

    private static func planWithoutHost(_ localID: SessionID?) -> EndlessSessionPlan {
        if let localID {
            return EndlessSessionPlan(step: .resume(localID), origin: .local, publish: true)
        }
        return EndlessSessionPlan(step: .create, origin: .none, publish: true)
    }
}

/// Characters allowed inside one URL path *component* supplied by the host.
///
/// `urlPathAllowed` deliberately keeps `/`, so a value meant to be a single segment can escape onto
/// another path. Subtracting the separator keeps it one segment; letters, digits, `-`, `_` and `.`
/// survive.
public enum URLPath {
    public static let componentAllowed: CharacterSet = CharacterSet.urlPathAllowed
        .subtracting(CharacterSet(charactersIn: "/"))
}
