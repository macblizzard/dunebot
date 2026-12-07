import AVFoundation
import Foundation

/// One speech channel for the whole window.
///
/// Read aloud used to live only inside a row's context menu, with a `static` synthesizer and no
/// state: nothing on screen said a message was being read, and a second "Read Aloud" talked over
/// the first. This type owns the single voice, so the row that is speaking can show *Stop* and
/// every other row can offer *Read aloud*.
///
/// **The host speaks when it can.** Settings → Voice names a text-to-speech provider and a voice;
/// `/v1/voice/synthesize` turns one sentence into audio with that provider, and this type plays it.
/// The built-in `AVSpeechSynthesizer` is the fallback, not the other way round: a host without a
/// TTS key (or one that cannot be reached) still reads the message, just in the system voice.
/// Long messages are split at sentence boundaries because the route caps one request at 4 000
/// characters.
///
/// Not `@MainActor`: `AVSpeechSynthesizerDelegate` callbacks arrive on the synthesiser's own
/// queue, and touching `@Published` off the main thread is what a wrapper class would be for.
/// State is written on the main queue, and every start/stop bumps `generation` so a request or a
/// player loop that wakes up late does nothing.
final class SpeechReader: NSObject, ObservableObject, AVSpeechSynthesizerDelegate {
    static let shared = SpeechReader()

    /// The transcript row currently being read, if any.
    @Published private(set) var speakingEntryID: String?

    /// How a line becomes audio on the host. `nil` when the app has no paired host, which is the
    /// preview and UI-test case; the built-in voice then reads everything.
    var remoteSynthesize: ((String) async throws -> Data)?

    private let synthesizer = AVSpeechSynthesizer()
    private var player: AVAudioPlayer?
    /// Every start and stop bumps this. A host reply, a playback loop or a delegate callback that
    /// wakes with a different value belongs to a reading the owner already left.
    private var generation = 0
    /// The generation the built-in synthesizer is speaking for, so its late `didFinish` cannot
    /// clear a host reading that started after it was cancelled.
    private var builtInGeneration = 0

    private override init() {
        super.init()
        synthesizer.delegate = self
    }

    /// Speak this message, or stop it if it is the one already speaking — one button, both jobs.
    func toggle(id: String, text: String) {
        if speakingEntryID == id {
            stop()
            return
        }
        stop()
        let spoken = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !spoken.isEmpty else { return }
        speakingEntryID = id
        generation += 1
        let current = generation

        guard let remoteSynthesize else {
            speakBuiltIn(spoken, generation: current)
            return
        }
        Task { [weak self] in
            guard let self else { return }
            do {
                for chunk in Self.chunks(spoken) {
                    try Task.checkCancellation()
                    let audio = try await remoteSynthesize(chunk)
                    try await self.play(audio, generation: current)
                }
                self.finish(current)
            } catch {
                // No key, no host, a provider that refused: the system voice still reads it.
                self.fallbackToBuiltIn(spoken, generation: current)
            }
        }
    }

    func stop() {
        generation += 1
        player?.stop()
        player = nil
        synthesizer.stopSpeaking(at: .immediate)
        if speakingEntryID != nil { speakingEntryID = nil }
    }

    // MARK: - Host audio

    /// Play one chunk and wait for it. `AVAudioPlayer` is created on the main queue; the wait polls
    /// its own `isPlaying`, so a stop (which stops the player) ends the loop with no continuation
    /// to leak.
    private func play(_ audio: Data, generation: Int) async throws {
        let started = await MainActor.run { () -> Bool in
            guard self.generation == generation else { return false }
            do {
                let player = try AVAudioPlayer(data: audio)
                self.player?.stop()
                self.player = player
                return player.play()
            } catch {
                return false
            }
        }
        guard started else {
            let current = await MainActor.run { self.generation == generation }
            if current { throw SpeechFailure.playback }
            return
        }
        while await MainActor.run(body: { self.generation == generation && (self.player?.isPlaying ?? false) }) {
            try await Task.sleep(nanoseconds: 100_000_000)
        }
    }

    private func finish(_ generation: Int) {
        DispatchQueue.main.async {
            guard self.generation == generation else { return }
            self.player = nil
            self.speakingEntryID = nil
        }
    }

    private func fallbackToBuiltIn(_ text: String, generation: Int) {
        DispatchQueue.main.async {
            guard self.generation == generation else { return }
            self.speakBuiltIn(text, generation: generation)
        }
    }

    // MARK: - Built-in voice

    /// The system voice, used when the host has no provider and as the fallback when it fails.
    private func speakBuiltIn(_ spoken: String, generation: Int) {
        builtInGeneration = generation
        let utterance = AVSpeechUtterance(string: spoken)
        utterance.rate = AVSpeechUtteranceDefaultSpeechRate
        synthesizer.speak(utterance)
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        builtInStopped()
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        builtInStopped()
    }

    private func builtInStopped() {
        DispatchQueue.main.async {
            guard self.generation == self.builtInGeneration else { return }
            self.speakingEntryID = nil
        }
    }

    // MARK: - Chunking

    /// Split at a paragraph or sentence boundary under the route's 4 000-character ceiling. One
    /// request per chunk means the first words start sooner and a failure half-way still leaves
    /// the rest to the built-in voice.
    static func chunks(_ text: String, limit: Int = 3_800) -> [String] {
        var chunks: [String] = []
        var rest = Substring(text)
        while rest.count > limit {
            let window = rest.prefix(limit)
            let cut = window.lastIndex(where: { $0 == "\n" })
                ?? window.lastIndex(where: { ".!?".contains($0) })
                ?? window.endIndex
            let piece = rest[..<cut].trimmingCharacters(in: .whitespacesAndNewlines)
            if !piece.isEmpty { chunks.append(piece) }
            rest = rest[cut...]
        }
        let tail = rest.trimmingCharacters(in: .whitespacesAndNewlines)
        if !tail.isEmpty { chunks.append(tail) }
        return chunks
    }
}

enum SpeechFailure: LocalizedError {
    case noHost
    case playback

    var errorDescription: String? {
        switch self {
        case .noHost: return "This Mac is not paired with a host."
        case .playback: return "The host's audio could not be played."
        }
    }
}
