// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "DuneApps",
    platforms: [.macOS(.v14), .iOS(.v17)],
    products: [
        .library(name: "DuneKit", targets: ["DuneKit"]),
        .library(name: "DuneUI", targets: ["DuneUI"]),
        .library(name: "DuneRender", targets: ["DuneRender"]),
        .library(name: "DuneAppKit", targets: ["DuneAppKit"]),
        .library(name: "DuneA2UI", targets: ["DuneA2UI"]),
        .library(name: "DuneCards", targets: ["DuneCards"]),
        .library(name: "DuneVoice", targets: ["DuneVoice"]),
    ],
    dependencies: [
        // Agent-driven UI: the official A2UI Swift renderer. Pinned to the last Swift release
        // (v0.11.0+swift); the protocol version we validate against is v1.0 on both sides.
        // Its manifest is swift-tools-version 6.1, so the build Mac and CI need a 6.1 toolchain
        // (Xcode 16.3+; the macos-26 runners already have it).
        .package(url: "https://github.com/a2ui-project/a2ui", .upToNextMinor(from: "0.11.0")),
    ],
    targets: [
        // Wire protocol, transport, stores. No UI, no SwiftUI.
        .target(name: "DuneKit", path: "Sources/DuneKit"),
        // The house design system: tokens + components. It imports DuneRender for the shared
        // Markdown preview a library file needs, so a Markdown file is formatted the same way on
        // both app shells instead of each shell growing a second renderer.
        .target(name: "DuneUI", dependencies: ["DuneKit", "DuneRender"], path: "Sources/DuneUI",
                resources: [.process("Resources")]),
        // Incremental markdown / code / tool-output rendering.
        .target(name: "DuneRender", dependencies: ["DuneKit"], path: "Sources/DuneRender"),
        // Shared application state consumed by both app shells.
        .target(name: "DuneAppKit", dependencies: ["DuneKit"], path: "Sources/DuneAppKit"),
        // Native agent cards (`card.v1`): the third renderer, preferred only when its own marker is
        // present. Foundation + SwiftUI, DuneKit only — the theme is injected, so it never imports
        // the design system and can be tested without an app.
        .target(name: "DuneCards", dependencies: ["DuneKit"], path: "Sources/DuneCards"),
        // Hands-free voice conversation: the VAD, the endpointing gate, the text policy and the
        // AVFoundation capture, with no design-system dependency so the same loop runs in both
        // shells. `DuneVoiceCore` above is the phone's *transport*; this is the conversation.
        .target(name: "DuneVoice", path: "Sources/DuneVoice"),
        // Native agent-driven UI: decodes the inline A2UI surface a reply carries and draws it
        // with the official SDK's SwiftUI catalog. Isolated in its own target so the parser is
        // testable without a simulator and the app shells only depend on it where they draw.
        .target(name: "DuneA2UI",
                dependencies: [
                    "DuneKit",
                    .product(name: "A2UISwiftCore", package: "a2ui"),
                    .product(name: "A2UISwiftUI", package: "a2ui"),
                    .product(name: "BasicCatalog", package: "a2ui"),
                    .product(name: "BasicCatalogSwiftUI", package: "a2ui"),
                ],
                path: "Sources/DuneA2UI"),
        // The phone's bridge voice client, compiled here (Foundation only, no SwiftUI)
        // so it can be unit-tested without an iOS simulator. The iOS target compiles
        // the same two files as part of the app module.
        .target(name: "DuneVoiceCore",
                path: "Apps/DuneMobile/Networking",
                sources: ["VoiceTransport.swift", "VoiceService.swift"]),
        // The attachment budget, name rules and downscaling ladder: Foundation only, for the
        // same reason as the voice core — the decisions can be tested without a simulator.
        .target(name: "DuneAttachmentCore",
                path: "Apps/DuneMobile/Networking",
                sources: ["AttachmentBudget.swift"]),

        .testTarget(name: "DuneKitTests", dependencies: ["DuneKit"], path: "Tests/DuneKitTests"),
        // The conversation's own behaviour: the endpointing gate, the barge detector, the text
        // policy and the WAV container, driven with synthesised levels instead of a microphone.
        // A separate target from `DuneVoiceTests` above, which tests the phone's *transport*.
        .testTarget(name: "DuneConversationTests", dependencies: ["DuneVoice"],
                    path: "Tests/DuneConversationTests"),
        .testTarget(name: "DuneAppKitTests", dependencies: ["DuneAppKit"], path: "Tests/DuneAppKitTests"),
        .testTarget(name: "DuneCardsTests", dependencies: ["DuneCards"], path: "Tests/DuneCardsTests"),
        .testTarget(name: "DuneRenderTests", dependencies: ["DuneRender"], path: "Tests/DuneRenderTests"),
        // The design system's own tests: the bot-avatar artwork, geometry and activity rules.
        .testTarget(name: "DuneUITests", dependencies: ["DuneUI"], path: "Tests/DuneUITests"),
        .testTarget(name: "DuneVoiceTests", dependencies: ["DuneVoiceCore"], path: "Tests/DuneVoiceTests"),
        .testTarget(name: "DuneAttachmentTests", dependencies: ["DuneAttachmentCore"], path: "Tests/DuneAttachmentTests"),
        // The surface parser: pure Foundation, so it runs without a simulator or a GPU.
        .testTarget(name: "DuneA2UITests", dependencies: ["DuneA2UI"], path: "Tests/DuneA2UITests"),
    ]
)
