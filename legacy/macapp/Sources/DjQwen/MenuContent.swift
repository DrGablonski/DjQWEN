import AppKit
import SwiftUI

struct MenuContent: View {
    @EnvironmentObject var app: AppModel
    @EnvironmentObject var client: StatusClient
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Button(app.menuNowPlaying) {}.disabled(true)
        Divider()
        Button(client.isPlaying ? "Pause" : "Wiedergabe/Pause") { client.toggle() }
        Button("Next") { client.skip() }
        Button("Stop") { client.stop() }
        Divider()
        Button("DjQwen öffnen") {
            NSApp.activate(ignoringOtherApps: true)
            openWindow(id: "main")
        }
        SettingsLink {
            Text("Einstellungen…")
        }
        Button("Beenden") { NSApp.terminate(nil) }
    }
}
