// swift-tools-version: 6.0
import PackageDescription

// CI-E2E fuer den Swift-Teil unter Linux: kompiliert die ECHTEN Kern-Client-Dateien der Mac-App
// (Symlinks nach macapp/Sources/DjQwen/Core: APIClient, Models, JSONValue, EventStream) zusammen
// mit einem Testtreiber und faehrt sie gegen einen laufenden `djqwen serve` (ci/e2e/stack.py).
// Alles andere aus der App (SwiftUI, AppKit, Keychain, Sidecar) bleibt aussen vor.
let package = Package(
    name: "DjQwenE2E",
    targets: [
        .executableTarget(
            name: "DjQwenE2E",
            path: "Sources/DjQwenE2E",
            // wie die App: Sprachmodus 5 (Concurrency-Pruefungen nur als Warnungen)
            swiftSettings: [.swiftLanguageMode(.v5)]
        )
    ]
)
