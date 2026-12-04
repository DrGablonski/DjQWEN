// swift-tools-version: 6.0
import PackageDescription

// Native SwiftUI-App um den Python-Kern (`python -m djqwen serve`).
// Kein Xcode-Projekt noetig: `swift build -c release` + `./bundle.sh` -> build/DjQwen.app.
let package = Package(
    name: "DjQwen",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(
            name: "DjQwen",
            path: "Sources/DjQwen",
            // Flache Ressourcen (eindeutige Dateinamen!) – .process wuerde Unterordner
            // plattklopfen und bei doppelten Namen (000.png) den Build abbrechen.
            // Clip-Paket (Bär v3) behaelt seine Ordnerstruktur: liegt neben Resources/, damit .process nicht flachklopft.
            resources: [.copy("BaerClips"), .process("Resources")],
            // Sprachmodus 5: Concurrency-Pruefungen nur als Warnungen.
            swiftSettings: [.swiftLanguageMode(.v5)],
            linkerSettings: [
                .linkedFramework("MediaPlayer"),
                .linkedFramework("Security"),
            ]
        )
    ]
)
