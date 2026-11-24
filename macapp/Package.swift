// swift-tools-version: 6.0
import PackageDescription

// Native SwiftUI-Menueleisten-/Fenster-App um den Python-Kern (djqwen serve).
// Kein Xcode-Projekt: `swift build -c release` + bundle.sh -> DjQwen.app.
let package = Package(
    name: "DjQwen",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(
            name: "DjQwen",
            path: "Sources/DjQwen",
            resources: [.process("Resources")],
            // Sprache V5: sonst Strict-Concurrency-Schmerz ohne Nutzen fuer uns.
            swiftSettings: [.swiftLanguageMode(.v5)]
        )
    ]
)
