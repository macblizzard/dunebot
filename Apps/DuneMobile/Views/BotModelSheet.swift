import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// A bot's model, effort level and aux/vision model — the phone's half of the desktop's three columns.
///
/// Asked for 2026-11-17: "on mobile there is no model sheet on the bot menu sidebar, its still inside the
/// edit menu only. pls remove the model selection from edit menu on mobile and make it just like the
/// desktop in the bot menu sidebar with all the same options like the desktop version".
///
/// A phone has one column, not three, so the same three answers are three rows that each open their own
/// list: Provider → Model → Effort, with the aux/vision model underneath as its own row. The order is the
/// desktop's, the vocabulary is the desktop's, and the two reads are the desktop's too — the catalogue
/// from `model.options`, the effort level and aux model from the bot's own config, so a host that cannot
/// answer the second read leaves those rows inert instead of claiming "provider default".
struct BotModelSheet: View {
    let bot: Bot
    @ObservedObject var model: AppModel

    @Environment(\.dismiss) private var dismiss

    @State private var catalog: ModelCatalog?
    @State private var settings: BotModelSettings?
    @State private var error: String?
    @State private var busy = false
    @State private var pending: ModelOption?
    @State private var confirmation = ""
    @State private var customModel = ""
    @State private var showingCustom = false
    @State private var query = ""

    var body: some View {
        NavigationStack {
            List {
                if let error {
                    Text(error)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.danger)
                }

                currentSection
                if let catalog {
                    providerSection(catalog)
                    modelSection(catalog)
                }
                effortSection
                auxSection(catalog)

                if model.selectedBotID == bot.id {
                    Section {
                        Text("The conversation you have open keeps the model it started with — reset it to use a new one. The effort level applies from the next turn.")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                    }
                }
            }
            .navigationTitle("Model")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") { dismiss() }
                    .duneFocusQuiet()
                }
            }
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
    }

    // MARK: - Current

    @ViewBuilder
    private var currentSection: some View {
        Section {
            // Which harness's catalogue this is. The list below is that driver's own answer
            // (`GET /v1/models?bot=`, the host's read of the bot's binding), so naming the harness
            // is what stops a bot's models being read as "the host's models".
            if let harness = model.harness(for: bot.id) ?? catalog?.driver {
                row(title: "Harness", detail: harness)
                    .accessibilityIdentifier("modelSheetHarness")
            }
            if let catalog, let settled = catalog.settled {
                // The same chain the desktop's sheet and the composer's pill print
                // (`ModelCatalog.settled`): the bot's pin, else the driver's default, else the
                // driver's name. A fresh host has no pin, and this row used to draw nothing for it.
                row(title: settled.label,
                    detail: settled.provider.isEmpty ? settled.id : "\(settled.provider) · \(settled.id)")
                // …and a catalogue the host cannot vouch for says so, in the host's own words,
                // above the list it still offers. Silence here would read as a complete answer.
                if let caveat = catalog.caveat {
                    Text(caveat)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .accessibilityIdentifier("modelCatalogueNote")
                }
            } else if let error {
                // The list is the host's answer, and there is none: a sentence about the state,
                // never a model that was not offered. The host's own words stay at the top of the
                // sheet; this is what they mean for the list. One sentence, drawn where the
                // catalogue would be — the sections below are gone with it, because inventing a
                // provider row here is how a single model once stood in for a whole catalogue.
                Text("The model list is what the host's driver can run, and the host did not answer — there is nothing to choose from until it does.")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textMuted)
                    .accessibilityIdentifier("modelListUnreachable")
            } else if catalog == nil {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Reading the model catalogue…")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textMuted)
                }
            } else {
                row(title: "The host named no model.", detail: "")
                    .foregroundStyle(Tokens.textMuted)
            }
        } header: {
            Text("Current")
        }
    }

    // MARK: - Provider → model → effort

    private func providerSection(_ catalog: ModelCatalog) -> some View {
        Section("Provider") {
            NavigationLink {
                providerList(catalog)
            } label: {
                row(title: catalog.settled?.provider ?? "Choose a provider",
                    detail: "\(providers(catalog).count) available")
            }
            .duneFocusQuiet()
        }
    }

    private func providerList(_ catalog: ModelCatalog) -> some View {
        List(providers(catalog), id: \.self) { name in
            Button {
                model_pick(catalog, provider: name)
            } label: {
                HStack {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(name).foregroundStyle(Tokens.textPrimary)
                        Text("\(catalog.options.filter { $0.provider == name }.count) models")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                    }
                    Spacer()
                    if catalog.settled?.provider == name {
                        Image(systemName: "checkmark").foregroundStyle(Tokens.accentText)
                    }
                }
            }
            .duneFocusQuiet()
        }
        .navigationTitle("Provider")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func modelSection(_ catalog: ModelCatalog) -> some View {
        Section("Model") {
            NavigationLink {
                modelList(catalog)
            } label: {
                row(title: catalog.settled?.label ?? "Choose a model",
                    detail: catalog.settled.map { $0.provider.isEmpty ? $0.id : $0.provider } ?? "—")
            }
            .duneFocusQuiet()
        }
    }

    /// Every model the host offers, grouped by provider — the desktop's middle column, one level
    /// down, searchable the way the desktop's is: a query narrows the rows to the ones whose
    /// `provider/model` id, bare id, label or provider it matches, and the groups shrink with them.
    /// The filter runs over `catalog.options` and nothing else — every row on screen is one the
    /// host sent, and a query that matches nothing names that instead of widening the list.
    private func modelList(_ catalog: ModelCatalog) -> some View {
        List {
            let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
            let visible = providers(catalog).filter { name in
                catalog.options.contains { $0.provider == name && matches($0) }
            }
            if visible.isEmpty {
                // Two empties, two sentences: the host listed nothing, and the query matched
                // nothing. Neither one widens the list to fill the space.
                Section {
                    Text(trimmed.isEmpty
                         ? "The host listed no models."
                         : "No models match “\(trimmed)”.")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textMuted)
                }
            }
            ForEach(visible, id: \.self) { name in
                Section(name) {
                    ForEach(catalog.options.filter { $0.provider == name && matches($0) }, id: \.self) { option in
                        Button {
                            Task { await select(option, confirmed: false) }
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(option.label).foregroundStyle(Tokens.textPrimary)
                                    Text(option.id)
                                        .font(TypeScale.font(TypeScale.caption))
                                        .foregroundStyle(Tokens.textMuted)
                                }
                                Spacer()
                                if option.id == catalog.settled?.id
                                    && option.provider == catalog.settled?.provider {
                                    Image(systemName: "checkmark").foregroundStyle(Tokens.accentText)
                                }
                            }
                        }
                        .disabled(busy)
                        .duneFocusQuiet()
                    }
                }
            }

            // The last row is an escape hatch: a model id the driver's `models` command has not
            // printed yet. The host accepts it when its provider is configured.
            Section {
                Button {
                    showingCustom.toggle()
                } label: {
                    HStack {
                        Label("Use a model id", systemImage: "keyboard")
                            .foregroundStyle(Tokens.textPrimary)
                        Spacer()
                        Image(systemName: showingCustom ? "chevron.up" : "chevron.down")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                            .accessibilityHidden(true)
                    }
                }
                .disabled(busy)
                .duneFocusQuiet()
                .accessibilityIdentifier("useModelIDRow")

                if showingCustom {
                    TextField("provider/model or model id", text: $customModel)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .accessibilityIdentifier("customModelField")
                    Button("Use this model") {
                        Task { await selectCustom() }
                    }
                    .disabled(busy || customModel.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .duneFocusQuiet()
                }
            } footer: {
                Text("A model id this host has not listed is accepted when its provider is configured.")
            }
        }
        .navigationTitle("Model")
        .navigationBarTitleDisplayMode(.inline)
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always),
                    prompt: Text("Search models"))
    }

    /// The desktop's filter, on the phone's list: a query matches an option's label (the bare id
    /// the host printed), its `provider/model` id, or its provider slug — so `deepseek`,
    /// `opencode-go/deepseek-v4.1-flash` and `opencode-go` all find the same row.
    private func matches(_ option: ModelOption) -> Bool {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return true }
        return option.label.localizedCaseInsensitiveContains(trimmed)
            || option.id.localizedCaseInsensitiveContains(trimmed)
            || option.provider.localizedCaseInsensitiveContains(trimmed)
    }

    /// Always a door. The level lives in the bot's own settings (the binding on a host with no
    /// engine, the profile's config on one that has an engine), so on a harness host this row used to
    /// wait for a read that never came: the route behind it did not exist there. The list is the
    /// sheet's own vocabulary, and a pick is one write with the host's answer, so it can be offered
    /// before this device knows which level is current.
    @ViewBuilder
    private var effortSection: some View {
        Section {
            NavigationLink {
                effortList(levels: settings?.efforts ?? BotModelSettings.standardEfforts,
                           current: settings?.effort)
            } label: {
                row(title: settings.map { $0.label(for: $0.effort) } ?? "Choose a level",
                    detail: "How hard it thinks")
            }
            .accessibilityIdentifier("effortRow")
            .duneFocusQuiet()
        } header: {
            Text("Effort")
        } footer: {
            Text("Set per bot, on the host. \"Provider default\" leaves it to whatever the model does on its own; \"Off\" disables thinking.")
        }
    }

    /// The current level ticks; an unread one ticks nothing, because "the host did not answer" and
    /// "the host says provider default" are different facts.
    private func effortList(levels: [BotModelSettings.EffortOption], current: String?) -> some View {
        List(levels) { level in
            Button {
                Task { await setEffort(level.id) }
            } label: {
                HStack {
                    Text(level.label).foregroundStyle(Tokens.textPrimary)
                    Spacer()
                    if current == level.id {
                        Image(systemName: "checkmark").foregroundStyle(Tokens.accentText)
                    }
                }
            }
            .disabled(busy)
            .accessibilityIdentifier("effortLevel.\(level.id.isEmpty ? "default" : level.id)")
            .duneFocusQuiet()
        }
        .navigationTitle("Effort")
        .navigationBarTitleDisplayMode(.inline)
    }

    // MARK: - Aux / vision

    /// The model that looks at pictures, always selectable. `Inherit the bot's model` is first
    /// because it is the default an absent setting means; the current value ticks when the host has
    /// said what it is, and ticks nothing while it has not.
    @ViewBuilder
    private func auxSection(_ catalog: ModelCatalog?) -> some View {
        Section {
            NavigationLink {
                if let catalog {
                    visionList(catalog, current: settings)
                } else {
                    row(title: catalog == nil ? "Reading the model catalogue…" : "", detail: "")
                        .foregroundStyle(Tokens.textMuted)
                }
            } label: {
                row(title: settings.map { $0.visionInherits ? "Inherit the bot's model" : $0.visionModel }
                        ?? "Inherit the bot's model",
                    detail: settings.map { $0.visionInherits
                        ? (catalog?.settled?.label ?? "the main model")
                        : $0.visionProvider } ?? "the main model")
            }
            .accessibilityIdentifier("auxRow")
            .duneFocusQuiet()
        } header: {
            Text("Aux · Vision model")
        } footer: {
            Text("The model that looks at pictures. Inheriting sends them to whatever answers the bot's turns; a separate one is cheaper when the main model is expensive.")
        }
    }

    private func visionList(_ catalog: ModelCatalog, current: BotModelSettings?) -> some View {
        List {
            Section {
                Button {
                    Task { await setVision(provider: "auto", visionModel: "") }
                } label: {
                    HStack {
                        Text("Inherit the bot's model").foregroundStyle(Tokens.textPrimary)
                        Spacer()
                        if current?.visionInherits != false {
                            Image(systemName: "checkmark").foregroundStyle(Tokens.accentText)
                        }
                    }
                }
                .accessibilityIdentifier("auxChoice.inherit")
                .duneFocusQuiet()
            }
            ForEach(providers(catalog), id: \.self) { name in
                Section(name) {
                    ForEach(catalog.options.filter { $0.provider == name }, id: \.self) { option in
                        Button {
                            Task { await setVision(provider: option.provider,
                                                   visionModel: option.id) }
                        } label: {
                            HStack {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(option.label).foregroundStyle(Tokens.textPrimary)
                                    Text(option.id)
                                        .font(TypeScale.font(TypeScale.caption))
                                        .foregroundStyle(Tokens.textMuted)
                                }
                                Spacer()
                                if current?.visionInherits == false,
                                   current?.visionProvider == option.provider,
                                   current?.visionModel == option.id {
                                    Image(systemName: "checkmark").foregroundStyle(Tokens.accentText)
                                }
                            }
                        }
                        .disabled(busy)
                        .accessibilityIdentifier("auxModel.\(option.id)")
                        .duneFocusQuiet()
                    }
                }
            }
        }
        .navigationTitle("Vision model")
        .navigationBarTitleDisplayMode(.inline)
    }

    // MARK: - Plumbing

    private func providers(_ catalog: ModelCatalog) -> [String] {
        var seen: [String] = []
        for option in catalog.options where !seen.contains(option.provider) {
            seen.append(option.provider)
        }
        return seen
    }

    private func row(title: String, detail: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(TypeScale.font(TypeScale.sm, weight: .medium))
                .foregroundStyle(Tokens.textPrimary)
            if !detail.isEmpty {
                Text(detail)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
            }
        }
    }

    /// Naming a provider is only a filter on the way to a model, so it sets the picker that the model list
    /// reads — the phone keeps the desktop's order without three live columns.
    private func model_pick(_ catalog: ModelCatalog, provider: String) {
        // The chosen provider's current model, or its first: a provider row that changes nothing when
        // tapped would be a dead control.
        guard let option = catalog.options.first(where: { $0.provider == provider }) else { return }
        Task { await select(option, confirmed: false) }
    }

    private var pendingBinding: Binding<Bool> {
        Binding(get: { pending != nil },
                set: { presented in if !presented { pending = nil } })
    }

    private func refresh() async {
        do {
            catalog = try await model.modelCatalog(for: bot.id)
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
        // The second read: the bot's own settings. Reported rather than swallowed, and never over a
        // catalogue error already on screen — the columns stay usable either way.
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

    private func select(_ option: ModelOption, confirmed: Bool) async {
        busy = true
        defer { busy = false }
        do {
            switch try await model.configureModel(botID: bot.id, model: option.id,
                                                  provider: option.provider, confirm: confirmed) {
            case .applied:
                await refresh()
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

    private func setVision(provider: String, visionModel: String) async {
        busy = true
        defer { busy = false }
        do {
            settings = try await model.setModelSettings(for: bot.id, visionProvider: provider,
                                                        visionModel: visionModel)
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }
}
