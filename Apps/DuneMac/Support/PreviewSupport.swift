import Foundation
import DuneAppKit
import DuneKit
import SwiftUI

/// Helpers that let every `#Preview` render a real workspace with no network.
///
/// Each one is an ordinary `AppModel` over `PreviewHostClient`, driven through the same
/// model API the live app uses — so a preview of an approval card is a preview of the
/// card *in place*, not a hand-assembled mock that could drift from the real path.

extension WorkspaceStore {
    /// Attach the preview client: `start()` + open the first session, no pairing sheet.
    func attachPreviewHost() async {
        await model.start()
        if let first = model.bots.first, model.selectedSessionID == nil {
            _ = await model.endlessSession(for: first.id)
        }
    }
}

/// A workspace over one preview scenario.
@MainActor
enum PreviewWorkspace {
    static func model(_ scenario: PreviewHostClient.Scenario = .sessions) -> AppModel {
        AppModel(client: PreviewHostClient(scenario: scenario), hostName: "dunebot")
    }

    static func store(_ scenario: PreviewHostClient.Scenario = .sessions) -> WorkspaceStore {
        WorkspaceStore(model: model(scenario))
    }

    /// A pairing that looks real and opens no connection.
    static let address = PairingAddress(baseURL: "wss://dune.example.ts.net",
                                        deviceID: "preview-device",
                                        refreshToken: "preview-refresh")
}
