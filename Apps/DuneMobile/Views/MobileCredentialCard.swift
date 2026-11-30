import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// Login cards on the phone: the same door the Mac has, at a different size.
///
/// A bot asks, the owner answers here, and the value goes from this sheet straight to the host — it is
/// never put in the conversation, and it is cleared from the view the moment it is sent.
@MainActor
final class MobileCredentialCenter: ObservableObject {
    @Published var card: CredentialCard?
    @Published var failure: String?

    private var polling: Task<Void, Never>?

    func watch(model: AppModel) {
        polling?.cancel()
        polling = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refresh(model: model)
                try? await Task.sleep(nanoseconds: 2_000_000_000)
            }
        }
    }

    func refresh(model: AppModel) async {
        guard let cards = try? await model.credentialCards() else { return }
        let next = cards.filter { !$0.isExpired }.sorted { $0.expiresAt < $1.expiresAt }.first
        if next?.id != card?.id { card = next }
    }

    func answer(_ values: [String: String], model: AppModel) async {
        guard let card else { return }
        do {
            try await model.answerCredentialCard(id: card.id, values: values)
            self.card = nil
            failure = nil
        } catch {
            // Same sentence as the Mac's: the host's reason, and for a stale card the real expiry.
            failure = CredentialCardFailure.sentence(for: error, card: card)
        }
    }

    func cancel(model: AppModel) async {
        guard let card else { return }
        try? await model.cancelCredentialCard(id: card.id)
        self.card = nil
    }

    /// Adopt a card this phone asked for — the Vault screen's "add a secret". Same reason as the Mac's:
    /// one masked sheet, not two.
    func adopt(_ card: CredentialCard) async {
        self.card = card
        failure = nil
    }
}

/// One card, in whichever shape it asked for.
struct MobileCredentialCardSheet: View {
    let card: CredentialCard
    let model: AppModel
    @ObservedObject var center: MobileCredentialCenter

    @State private var values: [String: String] = [:]
    @State private var sending = false

    var body: some View {
        NavigationStack {
            VStack(alignment: .leading, spacing: 16) {
                HStack(spacing: 8) {
                    Image(systemName: "lock.shield")
                        .foregroundStyle(Tokens.accent)
                    Text(card.store ? "Save a credential for \(card.site)" : "Sign in to \(card.site)")
                        .font(.headline)
                }

                if !card.note.isEmpty {
                    Text(card.note)
                        .font(.callout)
                        .foregroundStyle(Tokens.textMuted)
                }

                switch card.kind {
                case "choice": choice
                case "confirm": confirm
                default: secret
                }

                if let failure = center.failure {
                    Text(failure).font(.caption).foregroundStyle(.red)
                } else if card.expiresAt > 0 {
                    Text("Expires in \(max(0, Int(card.expiresAt - Date().timeIntervalSince1970)))s")
                        .font(.caption)
                        .foregroundStyle(Tokens.textMuted)
                }

                Spacer(minLength: 0)
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Tokens.canvas)
            .navigationTitle("Sign in")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { Task { await center.cancel(model: model) } }
                    .duneFocusQuiet()
                }
            }
        }
        .presentationDetents([.medium])
    }

    private var choice: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("How would you like to sign in?").font(.subheadline)
            ForEach(card.options, id: \.self) { option in
                Button {
                    send(["choice": option])
                } label: {
                    Text(option).frame(maxWidth: .infinity, alignment: .leading)
                }
                .buttonStyle(.bordered)
                .duneFocusQuiet()
            }
        }
    }

    private var confirm: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(card.options.first ?? "Use your saved connection?").font(.subheadline)
            HStack {
                Button("Use it") { send(["choice": "yes"]) }
                    .buttonStyle(.borderedProminent)
                    .duneFocusQuiet()
                Button("Not now") { Task { await center.cancel(model: model) } }
                    .buttonStyle(.bordered)
                    .duneFocusQuiet()
            }
        }
    }

    private var secret: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(card.fields, id: \.self) { field in
                Group {
                    // The host names the masked fields: a card asking for an "api key" is as private
                    // as one asking for a password, and this view does not need to know either word.
                    if card.isMasked(field) {
                        SecureField(field.capitalized, text: binding(field))
                    } else {
                        TextField(field.capitalized, text: binding(field))
                    }
                }
                .textFieldStyle(.roundedBorder)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            }
            Button(sending ? "Sending…" : card.submit) {
                let payload = values
                send(payload)
            }
            .buttonStyle(.borderedProminent)
            .disabled(sending || values.values.allSatisfy(\.isEmpty))
            .duneFocusQuiet()
            Text(card.destinationNote)
                .font(.caption)
                .foregroundStyle(Tokens.textMuted)
        }
    }

    private func binding(_ field: String) -> Binding<String> {
        Binding(get: { values[field] ?? "" }, set: { values[field] = $0 })
    }

    private func send(_ payload: [String: String]) {
        sending = true
        Task {
            await center.answer(payload, model: model)
            values = [:]          // nothing typed stays in this view
            sending = false
        }
    }
}
