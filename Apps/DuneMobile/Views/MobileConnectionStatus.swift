import SwiftUI
import DuneKit
import DuneAppKit
import DuneUI

extension AppModel.Connection {
    /// The chip and the banner both talk `TransportState`; the app's model has its own
    /// five-case vocabulary. One mapping, so the two can never disagree about "offline".
    var transportState: TransportState {
        switch self {
        case .idle: return .idle
        case .connecting: return .connecting
        case .connected: return .open
        case .reconnecting(let attempt): return .reconnecting(attempt: attempt)
        case .failed(let why): return .failed(why)
        case .offline: return .closed(reason: "offline")
        }
    }
}

/// `direct · 34 ms` — transport and round-trip in one pill.
struct MobileConnectionPill: View {
    let connection: AppModel.Connection
    let rttMS: Int?

    var body: some View {
        StatusChip.transport(connection.transportState, path: .direct, rttMS: rttMS)
    }
}

extension View {
    /// The reconnect strip, as an inset rather than a modal: it never takes the screen,
    /// it scrolls with nothing, and it disappears the moment the socket is back.
    ///
    /// `ConnectionBanner.kind(for:)` returns nil for idle/open, so a healthy connection costs
    /// zero vertical space; connecting, reconnecting and offline each get one compact strip.
    func mobileConnectionBanner(connection: AppModel.Connection,
                                turnRunning: Bool,
                                host: String,
                                cachedSince: Date? = nil,
                                nextRetryAt: Date? = nil,
                                retry: @escaping () -> Void) -> some View {
        safeAreaInset(edge: .top, spacing: 0) {
            MobileConnectionBannerHost(connection: connection,
                                       turnRunning: turnRunning,
                                       host: host,
                                       cachedSince: cachedSince,
                                       nextRetryAt: nextRetryAt,
                                       onRetry: retry)
        }
    }
}

/// Debounces the transient full-width strip: a fast in-flight connect should not flicker a warning,
/// while a connection still trying after ~0.8 s (or a known offline/failed state) is shown at once
/// with Retry now. Reduce Motion gets the same direct insertion without the slide.
private struct MobileConnectionBannerHost: View {
    let connection: AppModel.Connection
    let turnRunning: Bool
    let host: String
    let cachedSince: Date?
    let nextRetryAt: Date?
    let onRetry: () -> Void

    @State private var visible = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private static let appearDelay = Duration.milliseconds(800)

    var body: some View {
        Group {
            if visible, let kind = ConnectionBanner.kind(for: connection.transportState) {
                ConnectionBanner(kind,
                                 host: host,
                                 turnRunning: turnRunning,
                                 cachedSince: cachedSince,
                                 nextRetryAt: nextRetryAt,
                                 onRetry: onRetry)
                    .transition(reduceMotion ? .opacity : .move(edge: .top).combined(with: .opacity))
                    .accessibilityIdentifier("connectionBanner")
            }
        }
        .animation(Motion.press, value: visible)
        .animation(Motion.press, value: connection.transportState)
        .task(id: bannerKey) { await updateVisibility() }
    }

    private var bannerKey: String {
        "\(String(describing: connection.transportState))|\(cachedSince?.timeIntervalSince1970 ?? 0)"
    }

    private var isTransientAttempt: Bool {
        switch connection.transportState {
        case .connecting, .reconnecting: return true
        case .open, .idle, .closed, .failed: return false
        }
    }

    private func updateVisibility() async {
        guard ConnectionBanner.kind(for: connection.transportState) != nil else {
            visible = false
            return
        }
        if isTransientAttempt {
            visible = false
            do { try await Task.sleep(for: Self.appearDelay) } catch { return }
            guard !Task.isCancelled else { return }
        }
        visible = true
    }
}

// MARK: - Previews

#if DEBUG
#Preview("Connection pills") {
    VStack(alignment: .leading, spacing: 14) {
        MobileConnectionPill(connection: .connected, rttMS: 34)
        MobileConnectionPill(connection: .connecting, rttMS: nil)
        MobileConnectionPill(connection: .reconnecting(attempt: 2), rttMS: nil)
        MobileConnectionPill(connection: .offline, rttMS: nil)
        MobileConnectionPill(connection: .failed("host unreachable"), rttMS: nil)
    }
    .padding(20)
    .background(Tokens.canvas)
    .preferredColorScheme(.dark)
}
#endif

#if DEBUG
#Preview("Connection banner inset") {
    ScrollView {
        Text("Transcript")
            .foregroundStyle(Tokens.textMuted)
            .frame(maxWidth: .infinity)
            .padding(40)
    }
    .mobileConnectionBanner(connection: .reconnecting(attempt: 2),
                            turnRunning: true,
                            host: "dune.example.ts.net",
                            retry: {})
    .background(Tokens.canvas)
    .preferredColorScheme(.dark)
}
#endif
