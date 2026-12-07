import Foundation

/// One voice provider as the host describes it: what it can do, and whether it holds a key.
///
/// There is deliberately no field for the key itself. The host answers *configured* and never the
/// value, so no screen in either app can display — or accidentally log — a credential that has
/// already reached the host.
public struct VoiceProviderStatus: Equatable, Sendable, Identifiable {
    public let id: String
    public let label: String
    public let configured: Bool
    /// Whether this provider can serve speech-to-text (`/v1/voice/transcribe`).
    public let stt: Bool
    /// Whether this provider can serve text-to-speech (`/v1/voice/synthesize`).
    public let tts: Bool

    public init(id: String, label: String, configured: Bool, stt: Bool, tts: Bool) {
        self.id = id
        self.label = label
        self.configured = configured
        self.stt = stt
        self.tts = tts
    }
}

/// `GET /v1/settings/voice/voices` — one voice the active provider offers. Ids are provider ids
/// (`EXAVITQu4vr4xnSDxMaL`, `alloy`, `Kore`); names are what the picker shows.
public struct VoiceOption: Equatable, Sendable, Identifiable {
    public let id: String
    public let name: String

    public init(id: String, name: String) {
        self.id = id
        self.name = name
    }

    /// The answer's `voices` row, or nil when the host omits what a picker needs.
    static func decode(_ data: Data) -> [VoiceOption]? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = object["voices"] as? [[String: Any]] else { return nil }
        return rows.compactMap { row in
            guard let id = row["id"] as? String, !id.isEmpty else { return nil }
            return VoiceOption(id: id, name: row["name"] as? String ?? id)
        }
    }
}

/// `GET` / `PUT /v1/settings/voice` — the answer the Settings → Voice section draws.
///
/// The hosts that predate the route answer 404; the pane then says voice is not configurable there
/// instead of promising a field that does nothing.
public struct VoiceSettings: Equatable, Sendable {
    /// The provider id that hears, e.g. `groq`.
    public let sttProvider: String
    /// The provider id that speaks, e.g. `elevenlabs`.
    public let ttsProvider: String
    /// Both halves have a key, so a conversation works right now.
    public let ready: Bool
    /// One sentence naming what is missing: the host's own words, drawn under the section.
    public let detail: String
    /// The voice the active text-to-speech provider will use. Empty on hosts that predate the
    /// picker, which draw no choice rather than guessing one.
    public let ttsVoice: String
    public let providers: [VoiceProviderStatus]

    public init(sttProvider: String, ttsProvider: String, ready: Bool, detail: String,
                ttsVoice: String = "", providers: [VoiceProviderStatus]) {
        self.sttProvider = sttProvider
        self.ttsProvider = ttsProvider
        self.ready = ready
        self.detail = detail
        self.ttsVoice = ttsVoice
        self.providers = providers
    }

    /// The row for one provider id, or nil when the host does not know it.
    public func provider(_ id: String) -> VoiceProviderStatus? {
        providers.first { $0.id == id }
    }

    /// Providers that can hear, in the host's order — the picker's options.
    public var listeningProviders: [VoiceProviderStatus] { providers.filter(\.stt) }
    /// Providers that can speak, in the host's order.
    public var speakingProviders: [VoiceProviderStatus] { providers.filter(\.tts) }

    static func decode(_ data: Data) -> VoiceSettings? {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let stt = object["stt_provider"] as? String,
              let tts = object["tts_provider"] as? String,
              let ready = object["ready"] as? Bool else { return nil }
        let providers = (object["providers"] as? [[String: Any]] ?? []).compactMap { row -> VoiceProviderStatus? in
            guard let id = row["id"] as? String, let label = row["label"] as? String else { return nil }
            return VoiceProviderStatus(id: id,
                                       label: label,
                                       configured: row["configured"] as? Bool ?? false,
                                       stt: row["stt"] as? Bool ?? false,
                                       tts: row["tts"] as? Bool ?? false)
        }
        return VoiceSettings(sttProvider: stt,
                             ttsProvider: tts,
                             ready: ready,
                             detail: object["detail"] as? String ?? "",
                             ttsVoice: object["tts_voice"] as? String ?? "",
                             providers: providers)
    }

    /// The `PUT` body. `keys` carries only what the owner typed just now — the host keeps every
    /// key it already had, so a choice of provider and a new key cannot erase each other. `clear`
    /// names providers whose stored key should be removed.
    public static func body(keys: [String: String], clear: [String] = [],
                            sttProvider: String? = nil,
                            ttsProvider: String? = nil,
                            ttsVoice: String? = nil) -> [String: Any] {
        var body: [String: Any] = [:]
        if !keys.isEmpty { body["keys"] = keys }
        if !clear.isEmpty { body["clear"] = clear }
        if let sttProvider { body["stt_provider"] = sttProvider }
        if let ttsProvider { body["tts_provider"] = ttsProvider }
        if let ttsVoice { body["tts_voice"] = ttsVoice }
        return body
    }
}
