import AppKit
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)   // Dock-Icon + Fenster, dazu MenuBarExtra
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false  // Fenster zu = App bleibt in der Menueleiste
    }
}

@main
struct DjQwenApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @StateObject private var app = AppModel()

    var body: some Scene {
        WindowGroup("DjQwen", id: "main") {
            ContentView()
                .environmentObject(app)
                .environmentObject(app.client)
                .preferredColorScheme(.dark)
        }
        .windowResizability(.contentMinSize)
        .defaultSize(width: 460, height: 620)

        MenuBarExtra {
            MenuContent()
                .environmentObject(app)
                .environmentObject(app.client)
        } label: {
            Image(nsImage: app.trayLabelImage())
        }
        .menuBarExtraStyle(.menu)

        // Ergibt automatisch den App-Menue-Punkt „Einstellungen…“ (Apfel-Komma);
        // der Fenstertitel heisst in deutscher Oberflaeche „DjQwen Einstellungen“.
        Settings {
            SettingsView()
                .environmentObject(app)
                .environmentObject(app.client)
                .preferredColorScheme(.dark)
        }
    }
}

/// Halt Sidecar + Status-Client zusammen und liefert Anzeige-/Menue-Helfer.
@MainActor
final class AppModel: ObservableObject {
    let client: StatusClient
    let sidecar: SidecarManager

    init() {
        let client = StatusClient()
        self.client = client
        self.sidecar = SidecarManager(onReady: {
            Task { @MainActor in client.start() }
        })
        sidecar.start()
    }

    // ------------------------------------------------------------ Anzeige
    var connection: SidecarManager.ConnState { sidecar.state }

    var dotColor: Color {
        switch sidecar.state {
        case .connecting: return .gray
        case .ready: return client.status == nil ? .yellow : .green
        case .error: return .red
        }
    }
    var dotTooltip: String {
        switch sidecar.state {
        case .connecting: return "Verbinde mit DjQwen-Kern …"
        case .ready: return client.wsConnected
            ? "Verbunden (WebSocket)"
            : "Verbunden (Fallback-Polling)"
        case .error(let message): return message
        }
    }

    /// Now-Playing-Kurztext fuer die Menueleiste (max 24 Zeichen).
    var trayTitle: String {
        guard let title = client.trackTitle, !title.isEmpty else { return "" }
        return title.count > 24 ? String(title.prefix(24)) + "…" : title
    }

    /// Erste Menue-Einzee: „▶ Titel“ / „■ gestoppt“.
    var menuNowPlaying: String {
        if let title = client.trackTitle, !title.isEmpty {
            return "▶ " + (title.count > 40 ? String(title.prefix(40)) + "…" : title)
        }
        return client.isPlaying ? "▶" : "■ gestoppt"
    }

    /// Menueleisten-Label: Template-Icon + optional Songtitel als ein NSImage.
    func trayLabelImage() -> NSImage {
        let height: CGFloat = 18
        guard let url = Bundle.module.url(forResource: "TrayIcon", withExtension: "png"),
              let icon = NSImage(contentsOf: url)
        else { return NSImage(size: NSSize(width: height, height: height)) }
        icon.size = NSSize(width: height, height: height)
        let title = trayTitle
        guard !title.isEmpty else {
            icon.isTemplate = true
            return icon
        }
        let attrs: [NSAttributedString.Key: Any] = [.font: NSFont.menuBarFont(ofSize: 0)]
        let textSize = title.size(withAttributes: attrs)
        let width = height + 6 + ceil(textSize.width)
        let out = NSImage(size: NSSize(width: width, height: height))
        out.lockFocus()
        icon.draw(in: NSRect(x: 0, y: 0, width: height, height: height))
        title.draw(at: NSPoint(x: height + 6, y: (height - textSize.height) / 2),
                   withAttributes: attrs)
        out.unlockFocus()
        out.isTemplate = true
        return out
    }
}
