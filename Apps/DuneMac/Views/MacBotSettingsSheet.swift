import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// The Mac twin of the phone's `BotModelSettingsScreen`.
///
/// Same two jobs, same order and same rules: a description stored on the host, and the profile's
/// default model chosen from a searchable catalogue. The confirmation gate is the host's, not this
/// sheet's — a refusal comes back as `.confirmationRequired(message)` and is only retried with
/// `confirm: true` after the user reads that sentence.
///
/// A live conversation keeps the model it was created with; the host pins it per session, so the
/// footer says what changing the default does and does not do.
struct MacBotSettingsSheet: View {
    @ObservedObject var model: AppModel
    @ObservedObject var store: WorkspaceStore
    let bot: Bot
    /// True when this bot's conversation is the one on screen (the copy differs, the write does not).
    let conversationIsOpen: Bool

    @Environment(\.dismiss) private var dismiss

    @State private var showingSoul = false
    @State private var showingMemory = false
    @State private var showingDelete = false
    @State private var deleteError: String?
    @State private var deleting = false
    @State private var error: String?

    @State private var descriptionText: String
    @State private var savedDescription: String
    @State private var descriptionBusy = false
    @State private var descriptionError: String?
    @State private var descriptionSaved = false

    /// The host's three harnesses and the one this bot is bound to.
    ///
    /// The choice is a **binding**, not a bot field this side keeps: `PATCH /v1/bots/{bot}` writes
    /// `harness`, and the roster read that follows is what the row and the model sheet believe.
    @State private var harnesses: [HarnessOption] = []
    @State private var harness: String?
    @State private var savedHarness: String?
    @State private var harnessBusy = false
    @State private var harnessError: String?

    /// The pet switch, mirrored from `PetSettings` so a pet closed from its own menu moves it.
    @State private var petEnabled: Bool
    /// The face the Avatar tab is showing right now — the editor's draft, reported by
    /// `onFaceChange`. Nil until the Avatar tab has appeared (or when the bot has no face at all),
    /// in which case the header draws the sheet's own copy of what the host stores.
    @State private var liveFace: BotAvatarSelection?
    /// Which tab of the sheet is showing. Two, not more: what the bot is, and what its avatar looks
    /// like. The avatar is its own tab because editing a face is a different job from editing a
    /// description, and mixing them put a paste box under the name field.
    @State private var tab: SettingsTab = .about

    enum SettingsTab: String, CaseIterable, Identifiable {
        case about = "About"
        case avatar = "Avatar"
        var id: String { rawValue }
    }

    init(model: AppModel, store: WorkspaceStore, bot: Bot, conversationIsOpen: Bool) {
        self.model = model
        self.store = store
        self.bot = bot
        self.conversationIsOpen = conversationIsOpen
        _descriptionText = State(initialValue: bot.description ?? "")
        _savedDescription = State(initialValue: bot.description ?? "")
        _petEnabled = State(initialValue: PetSettings.isEnabled(bot.id))
    }

    var body: some View {
        VStack(spacing: 0) {
            titleBar
            Hairline()
            Picker("Section", selection: $tab) {
                ForEach(SettingsTab.allCases) { tab in Text(tab.rawValue).tag(tab) }
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .padding(.horizontal, 16)
            .padding(.top, 10)
            .padding(.bottom, 2)
            .duneFocusQuiet()

            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 18) {
                    if tab == .avatar {
                        avatarTab
                    } else {
                        aboutContent
                    }
                }
                .padding(16)
            }
        }
        // A fixed height could not fit a short window; the inner ScrollView takes whatever
        // height the sheet is given between the floor and the ceiling.
        .frame(width: 520)
        .frame(minHeight: 420, idealHeight: 560, maxHeight: 560)
        .background(Tokens.canvas)
        .sheet(isPresented: $showingMemory) {
            // The bot's memory, edited here: both files listed with their counts, one opened as plain
            // text, saved back through the host's own route.
            BotMemorySheet(botName: bot.displayName,
                           access: BotMemoryAccess(
                               load: { try await model.memory(for: bot.id) },
                               read: { name in try await model.memoryDocument(named: name, for: bot.id) },
                               save: { name, text in
                                   try await model.saveMemoryDocument(text, named: name, for: bot.id)
                               }))
            .duneSheetChrome()
        }
        .sheet(isPresented: $showingSoul) {
            SoulEditorSheet(
                botName: bot.displayName,
                fields: { await model.soulFields(for: bot.id) })
            .duneSheetChrome()
        }
    }

    /// What the bot is: its prompt file, its description and its pet.
    ///
    /// The face is *not* chosen here. It was — this tab carried a button of its own that opened the
    /// old shape-and-colour picker, a second chooser beside the Avatar tab's own editor, and the two
    /// could disagree about which face a bot wore. The Avatar tab is now the only door: choosing a
    /// body and a colour there is choosing the face, and this tab keeps the things that are not a
    /// face.
    @ViewBuilder
    private var aboutContent: some View {
        if let error {
            Text(error)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.danger)
                .fixedSize(horizontal: false, vertical: true)
        }

        if let iconError = store.botFacesError {
            Text("Could not refresh bot icons: \(iconError)")
                .font(TypeScale.font(TypeScale.caption)).foregroundStyle(Tokens.danger)
        }
        soulSection
        harnessSection
        descriptionSection
        petSection

        dangerSection
    }

    /// The Avatar tab: the bot's face, from either family.
    ///
    /// Saving here writes one family and clears the other — a drawn avatar, or the one string
    /// `bots.color` holds — and nothing else: no config, no soul. A bot with neither keeps the face
    /// its id derives, which is what Reset returns it to.
    @ViewBuilder
    private var avatarTab: some View {
        OpenBotAvatarEditor(
            botID: bot.id,
            botName: bot.displayName,
            stored: store.botAvatars[bot.id],
            face: store.botFaces[bot.id],
            previewState: OpenBotAvatarState(activity: store.activity(for: bot.id)),
            // The header draws this same face: while the tab is open, what the person is choosing
            // is what sits beside the bot's name, not the face they have not saved over yet.
            onFaceChange: { liveFace = $0 },
            save: { selection in
                try await store.saveBotAvatar(botID: bot.id, selection: selection)
            }
        )
    }

    // MARK: Chrome

    /// The face this bot wears everywhere else, so the sheet is recognisable before its name
    /// is read — and while the Avatar tab is open, the face being *edited*: the editor reports its
    /// draft through `onFaceChange`, so the header and the 200 pt preview cannot disagree. Before
    /// this, the header drew the stored face only, so picking Cat and then Mug left a Cat up here
    /// and read exactly like the preset row doing nothing.
    @ViewBuilder
    private var headerAvatar: some View {
        // While the Avatar tab is open this is the draft; on any other tab it is what the host has,
        // because a draft nobody is looking at should not be presented as the bot's face.
        switch tab == .avatar ? liveFace : nil {
        case .custom(let document):
            BotAvatarView(identity: bot.id, size: BotAvatarSize.settingsHeader, animates: false,
                          document: document)
        case .classic(let choice):
            // The other family: the chosen shape-and-palette face, not the stored drawing.
            BotAvatarView(identity: bot.id, color: choice.raw, size: BotAvatarSize.settingsHeader,
                          animates: false, ignoresStoredAvatar: true)
        case nil:
            // Nothing drawn yet in this session (the About tab, or a bot with neither family): the
            // sheet's own copy of what the host stores — body, colour and material together — so
            // this header never depends on the environment reaching a presented sheet.
            BotAvatarView(identity: bot.id, color: store.botFaces[bot.id]?.raw,
                          size: BotAvatarSize.settingsHeader, animates: false,
                          document: store.botAvatars[bot.id])
        }
    }

    private var titleBar: some View {
        HStack(spacing: 10) {
            headerAvatar

            VStack(alignment: .leading, spacing: 1) {
                Text(bot.displayName)
                    .font(TypeScale.font(Tokens.textLG, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)

                Text(bot.id == bot.displayName ? "Dunebot profile" : bot.id)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .lineLimit(1)
            }

            Spacer(minLength: 8)

            DuneButton("Done", kind: .secondary, size: .small) {
                dismiss()
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
    }

    /// The one verb in this sheet that cannot be undone, so it is alone and last.
    ///
    /// Deleting a bot used to live only under Manage bots — a list of switches, which is where you
    /// go to hide a row, not to remove one (requested 2026-11-14 for both shells).
    private var dangerSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("DELETE")
            DuneButton(deleting ? "Deleting…" : "Delete this bot…",
                          kind: .secondary,
                          size: .small,
                          isDisabled: deleting || store.pairing == nil || store.pairing?.isTicketOnly == true) {
                showingDelete = true
            }
            Text("Removes \(bot.displayName) from the host and from every device. The host keeps an "
                 + "archive of its files; adding it back does not restore this conversation.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            if let deleteError {
                Text(deleteError)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .alert("Delete \(bot.displayName)?", isPresented: $showingDelete) {
            Button("Cancel", role: .cancel) {}
            .duneFocusQuiet()
            Button("Delete bot", role: .destructive) {
                deleting = true
                deleteError = nil
                Task {
                    do {
                        try await model.deleteBot(bot.id)
                        dismiss()
                    } catch {
                        deleteError = error.localizedDescription
                    }
                    deleting = false
                }
            }
            .duneFocusQuiet()
        } message: {
            Text("This cannot be undone from the app.")
        }
    }

    /// The bot's own text — the persona it is told to be and its `SOUL.md`, and the two documents its
    /// memory lives in. Buttons, because the editors are real text surfaces and not fields that fit in
    /// a settings column.
    private var soulSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("IDENTITY AND MEMORY")
            // One pane, two fields: the persona and the soul are separate documents on a host
            // (`binding.json` and `instructions/soul.md`), so the pane names both rather than
            // calling the persona by the soul's file name.
            DuneButton("Soul and persona…", kind: .secondary, size: .small) {
                showingSoul = true
            }
            // Read-only, and read fresh: the agent rewrites these two whenever it learns something.
            DuneButton("Memory…", kind: .secondary, size: .small) {
                showingMemory = true
            }
            Text("Who this bot is: the persona and the SOUL.md it reads on every turn. Saved to the host; a conversation already open keeps what it started with until it is reset.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: Harness

    /// Which agent answers as this bot: `opencode`, `omp` or `codex`.
    ///
    /// The list is the host's (`GET /v1/providers`) and the write is the host's (`PATCH
    /// /v1/bots/{bot}` with `harness`), so this section holds no list of its own and no guess. An
    /// installed harness is selectable whether or not it is signed in — the row says "not signed in
    /// — Sign in in Providers" — and an uninstalled one is disabled with its reason, because a bot
    /// bound to a CLI the host cannot run is a bot whose every turn fails.
    private var harnessSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("HARNESS")

            HarnessPicker(options: harnesses,
                          selection: Binding(get: { harness },
                                             set: { chosen in
                                                 guard let chosen, chosen != savedHarness else { return }
                                                 harness = chosen
                                                 Task { await chooseHarness(chosen) }
                                             }),
                          isEnabled: !harnessBusy,
                          emptySentence: "Reading the host's harnesses…")

            if harnessBusy {
                HStack(spacing: 6) {
                    SpinningRing(color: Tokens.textDim, size: 9, lineWidth: 1.3)
                    Text("Saving")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
            } else if let harnessError {
                Text(harnessError)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Text("The agent that answers as this bot. Changing it keeps the conversation; the model "
                 + "menu then lists this harness's own models.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .fixedSize(horizontal: false, vertical: true)
        }
        .task { await readHarnesses() }
    }

    /// The host's answer, and the harness the binding currently names.
    private func readHarnesses() async {
        harnesses = HarnessOption.options(from: (try? await model.providerCredentials()) ?? [])
        let current = model.harness(for: bot.id) ?? harness
        harness = current
        savedHarness = current
    }

    /// One write, and the host's own sentence if it refuses — a harness the host cannot run is a
    /// `422` written for a person, not something this sheet paraphrases.
    private func chooseHarness(_ chosen: String) async {
        harnessBusy = true
        harnessError = nil
        defer { harnessBusy = false }
        do {
            try await model.setBotHarness(chosen, for: bot.id)
            savedHarness = chosen
            // The picker's notes follow the host (`signed in as …`), and the roster read inside
            // `setBotHarness` is what makes the new binding the row's own answer.
            await readHarnesses()
        } catch {
            harnessError = error.localizedDescription
            harness = savedHarness
        }
    }

    // MARK: Desktop pet

    /// The desktop pet: a small window for this bot, on this Mac only.
    ///
    /// The switch writes the key the controller reads (`PetSettings`), which is also the key the
    /// pet's own **Close pet** menu writes `false` to — so the two surfaces are one setting, not two
    /// that have to be kept in step.
    private var petSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("DESKTOP PET")

            Toggle(isOn: Binding(get: { petEnabled },
                                 set: { setPetEnabled($0) })) {
                Text("Show \(bot.displayName) on the desktop")
                    .font(TypeScale.font(Tokens.textSM))
                    .foregroundStyle(Tokens.textPrimary)
            }
            .duneFocusQuiet()

            DuneButton("Bring it here", kind: .secondary, size: .small) {
                DesktopPetController.shared.bringHere(bot)
                petEnabled = PetSettings.isEnabled(bot.id)
            }

            Text("A small \(bot.displayName) that floats above your windows and answers a click. "
                 + "Which pets are out is this Mac's own choice — nothing about it is stored on the host.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .fixedSize(horizontal: false, vertical: true)
        }
        // Closed from the pet's own menu while this sheet is open: the toggle follows.
        .onReceive(NotificationCenter.default.publisher(for: PetSettings.changedNotification)) { note in
            guard (note.userInfo?[PetSettings.botKey] as? String) == bot.id else { return }
            petEnabled = PetSettings.isEnabled(bot.id)
        }
    }

    private func setPetEnabled(_ enabled: Bool) {
        petEnabled = enabled
        DesktopPetController.shared.setEnabled(enabled, for: bot)
    }

    // MARK: Description

    private var descriptionSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionCaption("DESCRIPTION")

            TextField("What this bot does",
                      text: $descriptionText,
                      prompt: Text("What this bot does").foregroundColor(Tokens.textPlaceholder),
                      axis: .vertical)
                .textFieldStyle(.plain)
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textPrimary)
                .tint(Tokens.accent)
                .lineLimit(1...3)
                .padding(.horizontal, 9)
                .padding(.vertical, 7)
                .background(
                    RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                        .fill(Tokens.control)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                        .strokeBorder(Tokens.borderStrong, lineWidth: 1)
                )
                .disabled(descriptionBusy)

            HStack(spacing: 8) {
                DuneButton("Save description", kind: .secondary, size: .small,
                              isDisabled: descriptionBusy || trimmedDescription == savedDescription) {
                    Task { await writeDescription() }
                }

                if descriptionBusy {
                    SpinningRing(color: Tokens.textDim, size: 9, lineWidth: 1.3)
                } else if let descriptionError {
                    Text(descriptionError)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.danger)
                        .lineLimit(2)
                } else if descriptionSaved {
                    Text("Saved")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                }
            }

            Text("Shown under this bot's name in the list. Stored on the host, so it follows the bot to every device.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var trimmedDescription: String {
        descriptionText.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func writeDescription() async {
        descriptionBusy = true
        descriptionError = nil
        descriptionSaved = false
        defer { descriptionBusy = false }
        let text = trimmedDescription
        do {
            try await model.configureDescription(botID: bot.id, description: text)
            descriptionText = text
            savedDescription = text
            descriptionSaved = true
        } catch {
            descriptionError = error.localizedDescription
        }
    }

}

// MARK: - Previews

private struct MacBotSettingsSheetPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        MacBotSettingsSheet(model: store.model,
                            store: store,
                            bot: Bot(id: "assistant", displayName: "Assistant",
                                     description: "Personal assistant on this host"),
                            conversationIsOpen: true)
            .preferredColorScheme(.dark)
    }
}

#if DEBUG
#Preview("Bot settings") {
    MacBotSettingsSheetPreview()
}
#endif
