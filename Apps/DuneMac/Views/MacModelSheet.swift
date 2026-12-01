import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// Which model this bot thinks with — its own door, off the bot's pill panel.
///
/// It used to live at the bottom of Bot settings, under the icon, the soul and the description: a
/// catalogue of dozens of providers in a sheet you opened to change a description, so the delete
/// verb was a scroll away from a long list that had nothing to do with it (reported 2026-11-14).
/// A model is a fact about how the bot answers, not who it is, so it gets the panel row the other
/// facts get.
///
/// ## Three answers, three columns
///
/// Asked for 2026-11-17: "update model selection sheet to include provider, then model, then effort
/// level. also add option to select aux/vision model". The catalogue is a list of providers *of* lists
/// of models, and one flat list of a thousand names hides which account a pick bills; the effort level
/// is a fact about the pick rather than about the bot, so it sits beside the model it modifies. Provider
/// → model → effort, left to right, with the aux/vision model underneath because it is a second,
/// smaller question of the same shape.
///
/// The two halves come from different places on the host and are read separately: the catalogue from
/// `model.options`, the effort level and the aux model from the bot's own config. A host without the
/// config route still draws the catalogue, with the effort column disabled rather than wrong.
///
/// The confirmation gate is the host's, not this sheet's: a refusal comes back as
/// `.confirmationRequired(message)` and is only retried with `confirm: true` after the user reads
/// that sentence. A live conversation keeps the model it was created with — the host pins it per
/// session — so the footer says what changing the default does and does not do.
struct MacModelSheet: View {
    @ObservedObject var model: AppModel
    @ObservedObject var store: WorkspaceStore
    let bot: Bot
    /// True when this bot's conversation is the one on screen (the copy differs, the write does not).
    let conversationIsOpen: Bool

    @Environment(\.dismiss) private var dismiss

    @State private var catalog: ModelCatalog?
    @State private var settings: BotModelSettings?
    @State private var error: String?
    @State private var busy = false
    @State private var pending: ModelOption?
    @State private var confirmation = ""
    @State private var provider: String?
    @State private var query = ""
    @State private var customModel = ""
    @State private var showingCustom = false

    var body: some View {
        VStack(spacing: 0) {
            titleBar
            Hairline()

            ScrollView(.vertical, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 16) {
                    if let error {
                        Text(error)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    if let catalog {
                        currentSection(catalog)
                        columns(catalog)
                        auxSection(catalog)
                    } else if error == nil {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text("Reading the model catalogue…")
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textMuted)
                        }
                        .padding(.vertical, 8)
                    }
                }
                .padding(16)
            }
        }
        .frame(width: 720)
        .frame(minHeight: 460, idealHeight: 580, maxHeight: 660)
        .background(Tokens.canvas)
        .task { await refresh() }
        .alert("Confirm model", isPresented: pendingBinding) {
            Button("Cancel", role: .cancel) { pending = nil }
            .duneFocusQuiet()
            Button("Confirm") {
                guard let option = pending else { return }
                pending = nil
                Task { await select(option, confirmed: true) }
            }
            .duneFocusQuiet()
        } message: {
            Text(confirmation)
        }
    }

    private var titleBar: some View {
        HStack(spacing: 8) {
            SectionCaption("MODEL")
            Spacer(minLength: 8)
            DuneButton("Done", kind: .secondary, size: .small) { dismiss() }
                .keyboardShortcut(.cancelAction)
        }
        .padding(.horizontal, 16)
        .frame(height: 48)
    }

    private func currentSection(_ catalog: ModelCatalog) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            // Which harness's catalogue this is. The list below is that driver's own answer
            // (`GET /v1/models?bot=`, the host's read of the bot's binding), so naming the harness
            // is what stops a bot's models being read as "the host's models".
            SectionCaption("HARNESS · MODEL")
            Text(model.harness(for: bot.id) ?? catalog.driver ?? "—")
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(Tokens.textSecondary)
                .lineLimit(1)
                .accessibilityIdentifier("modelSheetHarness")
            SectionCaption("PROFILE DEFAULT")
            // The same chain the composer's pill prints (`ModelCatalog.settled`): the bot's pin,
            // else the driver's default, else the driver's name. A fresh host has no pin at all,
            // and "The host named no model." was a lie about a host that had just named two.
            Text(catalog.settled.map { "\($0.label) · \($0.provider)" } ?? "The host named no model.")
                .font(TypeScale.font(Tokens.textSM, weight: .medium))
                .foregroundStyle(catalog.current == nil ? Tokens.textMuted : Tokens.textPrimary)
                .lineLimit(1)

            // A non-authoritative catalogue is still a list to choose from — and the words that say
            // why it may be short are the host's own, printed here rather than swallowed.
            if let caveat = catalog.caveat {
                Text(caveat)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("modelCatalogueNote")
            }

            if let settings {
                Text("Effort: \(settings.label(for: settings.effort))")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            }
        }
    }

    // MARK: - Provider → model → effort

    private func columns(_ catalog: ModelCatalog) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionCaption("PROVIDER · MODEL · EFFORT")

            HStack(alignment: .top, spacing: 10) {
                providerColumn(catalog)
                modelColumn(catalog)
                effortColumn
            }

            Text(conversationIsOpen
                 ? "The model becomes this bot's default. The conversation you have open keeps the model it started with — reset it to use the new one. The effort level applies from the next turn."
                 : "This becomes the bot's default for new conversations with this bot.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var providers: [String] {
        guard let catalog else { return [] }
        var seen: [String] = []
        for option in catalog.options where !seen.contains(option.provider) {
            seen.append(option.provider)
        }
        return seen
    }

    /// One row per provider, with its model count. Choosing a provider narrows the middle column instead
    /// of picking a model the person has not seen yet.
    private func providerColumn(_ catalog: ModelCatalog) -> some View {
        ScrollView(.vertical, showsIndicators: true) {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(providers, id: \.self) { name in
                    let count = catalog.options.filter { $0.provider == name }.count
                    // The provider that will answer, by the same chain the pill prints, so a
                    // fresh host opens on its driver's default instead of on nothing.
                    let isCurrentProvider = catalog.settled?.provider == name
                    let isChosen = (provider ?? catalog.settled?.provider) == name

                    Button {
                        provider = name
                        query = ""
                    } label: {
                        HStack(spacing: 6) {
                            VStack(alignment: .leading, spacing: 0) {
                                Text(name)
                                    .font(TypeScale.font(Tokens.textSM,
                                                         weight: isChosen ? .semibold : .regular))
                                    .foregroundStyle(Tokens.textPrimary)
                                    .lineLimit(1)
                                Text("\(count) model\(count == 1 ? "" : "s")")
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(Tokens.textMuted)
                            }
                            Spacer(minLength: 4)
                            if isCurrentProvider {
                                Image(systemName: "checkmark")
                                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                    .foregroundStyle(Tokens.accentText)
                                    .accessibilityHidden(true)
                            }
                        }
                        .padding(.horizontal, 8)
                        .padding(.vertical, 5)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .background(
                        RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                            .fill(isChosen ? Tokens.controlActive : .clear))
                    .disabled(busy)
                    .duneFocusQuiet()
                }
            }
        }
        .frame(width: 190)
        .frame(height: 214)
    }

    private func modelColumn(_ catalog: ModelCatalog) -> some View {
        let chosen = provider ?? catalog.settled?.provider
        let options = filteredOptions(catalog, provider: chosen)

        return VStack(alignment: .leading, spacing: 4) {
            MacSidebarSearchField(text: $query, prompt: "Search models")

            if options.isEmpty {
                Text("No models match “\(query.trimmingCharacters(in: .whitespacesAndNewlines))”.")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
            } else {
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(alignment: .leading, spacing: 1) {
                        ForEach(options, id: \.self) { option in
                            optionRow(option, current: catalog.settled)
                        }
                    }
                }
                .frame(height: 178)
            }

            // The last row is an escape hatch: a model id the driver's `models` command has not
            // printed yet. The host accepts it when its provider is configured, even though the
            // catalogue above does not list it.
            Divider()
                .padding(.vertical, 2)
            Button {
                showingCustom.toggle()
                if showingCustom { query = "" }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "keyboard")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .accessibilityHidden(true)
                    Text("Use a model id")
                        .font(TypeScale.font(Tokens.textSM, weight: .regular))
                        .foregroundStyle(Tokens.textPrimary)
                    Spacer(minLength: 4)
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 5)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(busy)
            .duneFocusQuiet()
            .accessibilityIdentifier("useModelIDRow")

            if showingCustom {
                HStack(spacing: 6) {
                    TextField("provider/model or model id", text: $customModel)
                        .textFieldStyle(.plain)
                        .font(TypeScale.font(Tokens.textSM))
                        .onSubmit { Task { await selectCustom() } }
                        .accessibilityIdentifier("customModelField")
                    DuneButton("Use", kind: .secondary, size: .small) {
                        Task { await selectCustom() }
                    }
                    .disabled(busy || customModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .padding(.horizontal, 8)
                Text("A model id this host has not listed is accepted when its provider is configured.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 8)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// The level this bot is pinned to, not the model's default: it lives in the bot's own settings —
    /// the binding on a host with no engine, the profile's config on a host with one — which is why
    /// it is written through the model-settings route rather than the catalogue's.
    ///
    /// Always selectable. It used to be disabled while `settings` was nil, with `The bot's config
    /// could not be read.` underneath, and on a host with no engine that sentence was *always* there:
    /// the route it read did not exist. A level is one write with one answer, so the host is asked
    /// whether or not this end knows the current one — and a refusal comes back in the host's own
    /// words (an unknown level, a turn in flight) rather than as an inert column.
    private var effortColumn: some View {
        VStack(alignment: .leading, spacing: 2) {
            let levels = settings?.efforts ?? BotModelSettings.standardEfforts
            ForEach(levels) { level in
                // Three states, not two: unknown (`nil`) ticks nothing, because "the host did not answer"
                // and "the host says provider default" are different answers and only one is a fact.
                let isChosen = settings.map { $0.effort == level.id } ?? false
                Button {
                    Task { await setEffort(level.id) }
                } label: {
                    HStack(spacing: 6) {
                        Text(level.label)
                            .font(TypeScale.font(Tokens.textSM, weight: isChosen ? .semibold : .regular))
                            .foregroundStyle(Tokens.textPrimary)
                            .lineLimit(1)
                        Spacer(minLength: 4)
                        if isChosen {
                            Image(systemName: "checkmark")
                                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                .foregroundStyle(Tokens.accentText)
                                .accessibilityHidden(true)
                        }
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .background(
                    RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                        .fill(isChosen ? Tokens.controlActive : .clear))
                .disabled(busy)
                .accessibilityIdentifier("effortLevel.\(level.id.isEmpty ? "default" : level.id)")
                .duneFocusQuiet()
            }
        }
        .frame(width: 150, alignment: .leading)
    }

    // MARK: - Aux / vision

    /// The model that looks at pictures: a second provider → model pair, smaller, because it answers a
    /// narrower question and inheriting the bot's own model is the sensible default.
    ///
    /// Every row is selectable whether or not the current value was read: `Inherit the bot's model` is
    /// first because it *is* the default, and a pick is one write with the host's own answer. The line
    /// above the list only claims what the host actually said.
    private func auxSection(_ catalog: ModelCatalog) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionCaption("AUX · VISION MODEL")

            Text(settings.map { settings in
                settings.visionInherits
                    ? "Inheriting the bot's own model — \(catalog.settled?.label ?? "the main model")."
                    : "\(settings.visionModel) · \(settings.visionProvider)"
            } ?? "")
                .font(TypeScale.font(Tokens.textSM, weight: .medium))
                .foregroundStyle(Tokens.textPrimary)
                .lineLimit(1)

            HStack(alignment: .top, spacing: 10) {
                ScrollView(.vertical, showsIndicators: true) {
                    VStack(alignment: .leading, spacing: 2) {
                        auxChoice(label: "Inherit the bot's model", provider: "auto", model: "",
                                  chosen: settings?.visionInherits == true)
                        ForEach(providers, id: \.self) { name in
                            auxChoice(label: name, provider: name,
                                      model: firstModel(catalog, provider: name) ?? "",
                                      chosen: settings?.visionProvider == name
                                          && settings?.visionInherits == false)
                        }
                    }
                }
                .frame(width: 190)
                .frame(height: 132)

                VStack(alignment: .leading, spacing: 4) {
                    Text("Model for pictures")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)

                    let auxProviderName = settings?.visionInherits == false
                        ? (settings?.visionProvider ?? "")
                        : auxDefaultProvider
                    let options = filteredOptions(catalog, provider: auxProviderName)
                    if options.isEmpty {
                        Text("No models for this provider.")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.textMuted)
                    } else {
                        ScrollView(.vertical, showsIndicators: true) {
                            VStack(alignment: .leading, spacing: 1) {
                                ForEach(options, id: \.self) { option in
                                    auxModelRow(option)
                                }
                            }
                        }
                        .frame(height: 112)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }

            Text("Left on inherit, pictures go to whatever model answers this bot's turns. A separate vision model is cheaper when the main one is expensive — it is the model `vision_analyze` and the host's own image handling call.")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var auxDefaultProvider: String {
        catalog?.settled?.provider ?? providers.first ?? ""
    }

    private func auxChoice(label: String, provider: String, model: String, chosen: Bool) -> some View {
        Button {
            Task { await setVision(provider: provider, visionModel: model) }
        } label: {
            HStack(spacing: 6) {
                Text(label)
                    .font(TypeScale.font(Tokens.textSM, weight: chosen ? .semibold : .regular))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                if chosen {
                    Image(systemName: "checkmark")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(
            RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                .fill(chosen ? Tokens.controlActive : .clear))
        .disabled(busy)
        .accessibilityIdentifier("auxChoice.\(label)")
        .duneFocusQuiet()
    }

    private func auxModelRow(_ option: ModelOption) -> some View {
        let chosen = settings?.visionProvider == option.provider
            && settings?.visionModel == option.id
            && settings?.visionInherits == false
        return Button {
            Task { await setVision(provider: option.provider, visionModel: option.id) }
        } label: {
            HStack(spacing: 6) {
                Text(option.label)
                    .font(TypeScale.font(Tokens.textSM, weight: chosen ? .semibold : .regular))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                if chosen {
                    Image(systemName: "checkmark")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(busy)
        .accessibilityIdentifier("auxModel.\(option.id)")
        .duneFocusQuiet()
    }

    private func firstModel(_ catalog: ModelCatalog, provider: String) -> String? {
        catalog.options.first { $0.provider == provider }?.id
    }

    // MARK: - Rows

    private func optionRow(_ option: ModelOption, current: ModelOption?) -> some View {
        let isCurrent = option.id == current?.id && option.provider == current?.provider
        return Button {
            Task { await select(option, confirmed: false) }
        } label: {
            HStack(spacing: 8) {
                VStack(alignment: .leading, spacing: 0) {
                    Text(option.label)
                        .font(TypeScale.font(Tokens.textSM, weight: isCurrent ? .semibold : .regular))
                        .foregroundStyle(Tokens.textPrimary)
                        .lineLimit(1)

                    // The id, not the provider: the provider is the column this row lives in, and the id
                    // is what two same-named models on different providers differ by.
                    Text(option.id)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                }

                Spacer(minLength: 8)

                if isCurrent {
                    Image(systemName: "checkmark")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.accentText)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .hoverFill(rest: isCurrent ? Tokens.controlActive : .clear)
        .clipShape(RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous))
        .disabled(busy)
        .duneFocusQuiet()
    }

    /// Search narrows whichever provider column is selected; no provider shows everything, which is how a
    /// model whose provider the person cannot name is still reachable.
    private func filteredOptions(_ catalog: ModelCatalog, provider: String?) -> [ModelOption] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return catalog.options.filter { option in
            (provider == nil || provider == "" || option.provider == provider)
                && (trimmed.isEmpty
                    || option.label.localizedCaseInsensitiveContains(trimmed)
                    || option.id.localizedCaseInsensitiveContains(trimmed)
                    || option.provider.localizedCaseInsensitiveContains(trimmed))
        }
    }

    private var pendingBinding: Binding<Bool> {
        Binding(get: { pending != nil },
                set: { presented in
                    if !presented { pending = nil }
                })
    }

    private func refresh() async {
        do {
            catalog = try await model.modelCatalog(for: bot.id)
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
        // The effort level and the aux model are a second, independent read — the bot's own settings,
        // from the binding on a host with no engine. A failure is reported rather than swallowed: the
        // columns stay usable, and what the owner needed to know is on screen. The catalogue's error
        // is not overwritten by it.
        do {
            settings = try await model.modelSettings(for: bot.id)
        } catch {
            if self.error == nil { self.error = error.localizedDescription }
        }
    }

    /// The free-form row: `provider/model` or a bare id, written through the same
    /// `configureModel` → `PATCH /v1/bots/{bot}` path as a listed option. `provider` is only the part
    /// before the first `/`; a bare id sends an empty provider, and the host accepts it.
    private func selectCustom() async {
        let raw = customModel.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty else { return }
        let parts = raw.split(separator: "/", maxSplits: 1, omittingEmptySubsequences: false)
        let provider = parts.count > 1 ? String(parts[0]) : ""
        let label = parts.count > 1 ? String(parts[1]) : raw
        await select(ModelOption(id: raw, provider: provider, label: label), confirmed: false)
        if error == nil {
            customModel = ""
            showingCustom = false
        }
    }

    /// Mirrors the phone: ask without consent first, show the host's sentence, and only repeat the
    /// write with `confirm: true` when the user says so.
    private func select(_ option: ModelOption, confirmed: Bool) async {
        busy = true
        defer { busy = false }
        do {
            switch try await model.configureModel(botID: bot.id,
                                                 model: option.id,
                                                 provider: option.provider,
                                                 confirm: confirmed) {
            case .applied:
                await refresh()
                if bot.id == model.selectedBotID {
                    await store.refreshDuneModelLabel()
                }
            case .confirmationRequired(let message):
                confirmation = message
                pending = option
            }
        } catch {
            self.error = error.localizedDescription
        }
    }

    private func setEffort(_ level: String) async {
        busy = true
        defer { busy = false }
        do {
            settings = try await model.setModelSettings(for: bot.id, effort: level)
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }

    /// `visionModel`, not `model`: the property of that name is the app model this sheet writes through,
    /// and a parameter called `model` shadows it into a String (which has no setModelSettings, and the
    /// compiler says so in a way that reads like a library bug).
    private func setVision(provider: String, visionModel: String) async {
        busy = true
        defer { busy = false }
        do {
            settings = try await model.setModelSettings(for: bot.id,
                                                       visionProvider: provider,
                                                       visionModel: visionModel)
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }
}
