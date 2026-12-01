import SwiftUI
import DuneKit
import DuneAppKit
import DuneUI

/// The Mac's **Add skill** form: the same three fields the phone's sheet has, laid out as a panel.
///
/// What it does is one call, `AppModel.addSkill` — the shared layer's write, so the Mac and the phone
/// cannot create two different kinds of skill. The name is checked **as you type**, and the sentence
/// it prints is `SkillNameRule.refusal`, which is the host's own wording (`duned/src/bot_skills.rs`,
/// `name_refusal`): a form that says nothing until a round trip is a form that lets a person fill in
/// four fields before learning the first one was never going to work. Whatever the host answers on
/// the write is still printed verbatim — the rule on screen and the file on disk agree by
/// construction, and the file is the one that decides.
struct MacNewSkillForm: View {
    let botName: String
    let create: (String, String, String) async throws -> HostSkill

    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var summary = ""
    @State private var prose = ""
    @State private var failure: String?
    @State private var isSaving = false

    /// The live check, and it says nothing until there is something to say: an empty field at the
    /// start is not an error, it is an empty field.
    private var nameRefusal: String? {
        name.isEmpty ? nil : SkillNameRule.refusal(name)
    }

    private var canSave: Bool { SkillNameRule.isValid(name) && !isSaving }

    var body: some View {
        VStack(spacing: 0) {
            MacFormHeader(title: "Add skill", botName: botName,
                          addLabel: "Add", isSaving: isSaving, canAdd: canSave,
                          identifier: "newSkill.add",
                          onCancel: { dismiss() },
                          onAdd: { Task { await save() } })

            Divider()

            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    MacFormField(title: "Name",
                                 hint: "Lowercase letters, digits and single hyphens, starting and "
                                     + "ending with a letter or digit. It becomes the folder the "
                                     + "skill lives in, and the name \(botName) reaches for.") {
                        TextField("release-notes", text: $name)
                            .textFieldStyle(.roundedBorder)
                            .font(TypeScale.mono(TypeScale.sm))
                            .accessibilityIdentifier("newSkill.name")
                    }

                    // The refusal appears where the mistake is, while it is being made.
                    if let nameRefusal {
                        Label(nameRefusal, systemImage: "exclamationmark.circle")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("newSkill.nameRefusal")
                    }

                    MacFormField(title: "Description",
                                 hint: "The line the Skills list prints under the name. Leave it "
                                     + "empty and the list shows the name alone.") {
                        TextField("What it is for, in one line", text: $summary)
                            .textFieldStyle(.roundedBorder)
                            .accessibilityIdentifier("newSkill.description")
                    }

                    MacFormField(title: "Instructions (optional)",
                                 hint: "What \(botName) should do with it. This is the body of the "
                                     + "`SKILL.md` the host writes.") {
                        TextEditor(text: $prose)
                            .font(TypeScale.font(TypeScale.sm))
                            .frame(height: 120)
                            .overlay(RoundedRectangle(cornerRadius: 6)
                                .stroke(Tokens.border, lineWidth: 1))
                            .accessibilityIdentifier("newSkill.body")
                    }

                    if let failure {
                        Label(failure, systemImage: "exclamationmark.triangle")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("newSkill.failure")
                    }
                }
                .padding(16)
            }
        }
        .frame(width: 520, height: 470)
        .background(Tokens.canvas)
    }

    private func save() async {
        isSaving = true
        failure = nil
        do {
            _ = try await create(name.trimmingCharacters(in: .whitespacesAndNewlines), summary, prose)
            dismiss()
        } catch {
            failure = MacFormHeader.sentence(error)
        }
        isSaving = false
    }
}

/// The Mac's **Add MCP server** form: a transport, the fields that transport needs, and optional
/// key/value rows for its credentials.
///
/// The body is `MCPServerDraft.payload` — the same value the phone's sheet sends — so the two apps
/// add the same entry, and neither builds a request of its own. Only the chosen transport's fields
/// are on screen, so a stdio entry cannot arrive carrying a URL.
///
/// `env` and `headers` are **write-only**: the values go in the request, the host keeps them in a
/// 0600 file beside the bot's binding, and no answer ever contains one. Nothing here re-reads a
/// value after a save, because there is nothing to read — the row that lands reports key names.
struct MacNewMCPForm: View {
    let botName: String
    let create: (MCPServerDraft) async throws -> HostMCPServer

    @Environment(\.dismiss) private var dismiss
    @State private var draft = MCPServerDraft()
    @State private var failure: String?
    @State private var isSaving = false

    private var canSave: Bool { draft.isReady && !isSaving }

    var body: some View {
        VStack(spacing: 0) {
            MacFormHeader(title: "Add MCP server", botName: botName,
                          addLabel: "Add", isSaving: isSaving, canAdd: canSave,
                          identifier: "newServer.add",
                          onCancel: { dismiss() },
                          onAdd: { Task { await save() } })

            Divider()

            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    MacFormField(title: "Name",
                                 hint: "Lowercase letters, digits and single hyphens, starting and "
                                     + "ending with a letter or digit. It is the name \(botName) "
                                     + "calls this server by.") {
                        TextField("github", text: $draft.name)
                            .textFieldStyle(.roundedBorder)
                            .font(TypeScale.mono(TypeScale.sm))
                            .accessibilityIdentifier("newServer.name")
                    }

                    MacFormField(title: "Transport", hint: draft.transport.label) {
                        Picker("Transport", selection: $draft.transport) {
                            ForEach(MCPServerDraft.Transport.allCases, id: \.self) { transport in
                                Text(transport.rawValue).tag(transport)
                            }
                        }
                        .pickerStyle(.segmented)
                        .labelsHidden()
                        .accessibilityIdentifier("newServer.transport")
                        .duneFocusQuiet()
                    }

                    if draft.transport == .stdio {
                        MacFormField(title: "Command",
                                     hint: "The program this host runs to start the server — for "
                                         + "example `npx`, with its arguments below.") {
                            TextField("npx", text: $draft.command)
                                .textFieldStyle(.roundedBorder)
                                .font(TypeScale.mono(TypeScale.sm))
                                .accessibilityIdentifier("newServer.command")
                        }

                        MacFormField(title: "Arguments",
                                     hint: "One per line (`-y`, then the package name).") {
                            TextEditor(text: $draft.args)
                                .font(TypeScale.mono(TypeScale.sm))
                                .frame(height: 64)
                                .overlay(RoundedRectangle(cornerRadius: 6)
                                    .stroke(Tokens.border, lineWidth: 1))
                                .accessibilityIdentifier("newServer.args")
                        }

                        variableRows("Environment", rows: $draft.env, keyHint: "TOKEN",
                                     hint: "Passed to the command as its environment. The value is "
                                         + "sent once and never read back — the host keeps it and "
                                         + "the list shows the key only.")
                    } else {
                        MacFormField(title: "URL",
                                     hint: "The address this host calls. It starts with `http://` "
                                         + "or `https://`.") {
                            TextField("https://mcp.example.com/mcp", text: $draft.url)
                                .textFieldStyle(.roundedBorder)
                                .font(TypeScale.mono(TypeScale.sm))
                                .accessibilityIdentifier("newServer.url")
                        }

                        variableRows("Headers", rows: $draft.headers, keyHint: "Authorization",
                                     hint: "Sent with every request. The value is sent once and "
                                         + "never read back — the host keeps it and the list shows "
                                         + "the key only.")
                    }

                    if let failure {
                        Label(failure, systemImage: "exclamationmark.triangle")
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.danger)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("newServer.failure")
                    }
                }
                .padding(16)
            }
        }
        .frame(width: 520, height: 560)
        .background(Tokens.canvas)
    }

    /// One block of key/value rows with a delete per row and a button to add one.
    ///
    /// The value column is a `SecureField`: a credential typed into a form should not be readable
    /// across a desk, and it is never filled back in — the host does not send values.
    @ViewBuilder
    private func variableRows(_ title: String, rows: Binding<[MCPServerDraft.Variable]>,
                              keyHint: String, hint: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("\(title) (optional)")
                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                .textCase(.uppercase)
                .tracking(0.6)
                .foregroundStyle(Tokens.textSecondary)

            ForEach(rows) { $row in
                HStack(spacing: 8) {
                    TextField(keyHint, text: $row.key)
                        .textFieldStyle(.roundedBorder)
                        .font(TypeScale.mono(TypeScale.sm))
                    SecureField("value", text: $row.value)
                        .textFieldStyle(.roundedBorder)
                        .font(TypeScale.mono(TypeScale.sm))
                    Button {
                        rows.wrappedValue.removeAll { $0.id == row.id }
                    } label: {
                        Image(systemName: "minus.circle")
                    }
                    .buttonStyle(.plain)
                    .help("Remove this key")
                    .duneFocusQuiet()
                }
            }

            Button {
                rows.wrappedValue.append(MCPServerDraft.Variable())
            } label: {
                Label("Add key", systemImage: "plus.circle")
            }
            .buttonStyle(.plain)
            .font(TypeScale.font(TypeScale.sm))
            .duneFocusQuiet()

            Text(hint)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func save() async {
        isSaving = true
        failure = nil
        do {
            _ = try await create(draft)
            dismiss()
        } catch {
            failure = MacFormHeader.sentence(error)
        }
        isSaving = false
    }
}

/// The bar both of the Mac's forms share: what is being added, Cancel, and Add.
///
/// One piece so the two forms cannot drift on the button that matters — Add is disabled exactly when
/// the shared draft says it may not be pressed, and a spinner sits beside it while the host writes.
struct MacFormHeader: View {
    let title: String
    let botName: String
    let addLabel: String
    let isSaving: Bool
    let canAdd: Bool
    let identifier: String
    let onCancel: () -> Void
    let onAdd: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 1) {
                Text("\(title) · \(botName)")
                    .font(TypeScale.font(TypeScale.md, weight: .semibold))
                Text("The host performs the write; its own sentence is shown if it refuses.")
                    .font(TypeScale.font(TypeScale.sm))
                    .foregroundStyle(Tokens.textSecondary)
            }
            Spacer()
            Button("Cancel", action: onCancel)
                .keyboardShortcut(.cancelAction)
                .duneFocusQuiet()
            if isSaving {
                ProgressView().controlSize(.small)
            }
            Button(addLabel, action: onAdd)
                .keyboardShortcut(.defaultAction)
                .disabled(!canAdd)
                .accessibilityIdentifier(identifier)
                .duneFocusQuiet()
        }
        .padding(.horizontal, 16)
        .frame(height: 52)
    }

    /// The host's own sentence for a refusal, or the transport's when there was no route answer.
    static func sentence(_ error: Error) -> String {
        if let localized = error as? LocalizedError, let description = localized.errorDescription {
            return description
        }
        return error.localizedDescription
    }
}

/// A labelled field with its sentence underneath.
struct MacFormField<Content: View>: View {
    let title: String
    let hint: String
    let content: () -> Content

    init(title: String, hint: String, @ViewBuilder content: @escaping () -> Content) {
        self.title = title
        self.hint = hint
        self.content = content
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                .textCase(.uppercase)
                .tracking(0.6)
                .foregroundStyle(Tokens.textSecondary)
            content()
            Text(hint)
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
