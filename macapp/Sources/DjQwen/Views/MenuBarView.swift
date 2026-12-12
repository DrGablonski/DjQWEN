import AppKit
import SwiftUI

/// Inhalt des MenuBarExtra (Stil .window): Now Playing + Steuerung.
struct MenuBarView: View {
    @Environment(AppStore.self) private var store
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                ArtworkView(track: store.track, size: 64, cornerRadius: 8)
                VStack(alignment: .leading, spacing: 3) {
                    if let t = store.track {
                        Text(t.title)
                            .display(20, weight: .medium)
                            .lineLimit(2)
                        Text(t.artist)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                        SourceBadge(source: t.source)
                    } else {
                        Text(store.isOnline ? "Nichts läuft" : "Kern nicht verbunden")
                            .font(.headline)
                        Text(store.isOnline ? "DjQwen ist bereit." : store.sidecar.statusText)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(3)
                    }
                }
                Spacer(minLength: 0)
            }

            if store.dj.speaking, !store.dj.text.isEmpty {
                Label(store.dj.text, systemImage: "waveform")
                    .font(.caption)
                    .foregroundStyle(Theme.accent)
                    .lineLimit(3)
            }

            ScrubberView()
            HStack {
                Spacer()
                TransportControls()
                Spacer()
            }
            VolumeControl()

            Divider()

            Toggle(isOn: Binding(get: { store.djMode }, set: { _ in
                DJStart.toggle(store)
                if UIRouter.shared.sheet == .seed { showMain(nil) }
            })) {
                Label("DJ-Modus", systemImage: "music.mic")
            }
            .toggleStyle(.switch)
            .tint(Theme.accent)
            .font(.system(size: 13, weight: .medium))

            HStack {
                Button {
                    showMain(.ask)
                } label: {
                    Label("Frag DjQwen …", systemImage: "bubble.left")
                }
                Spacer()
                Button {
                    showMain(nil)
                } label: {
                    Label("Fenster", systemImage: "macwindow")
                }
            }
            .buttonStyle(.borderless)

            HStack {
                Button {
                    showMain(.settings)
                } label: {
                    Label("Einstellungen …", systemImage: "gearshape")
                }
                Spacer()
                Button(role: .destructive) {
                    NSApp.terminate(nil)
                } label: {
                    Label("Beenden", systemImage: "power")
                }
            }
            .buttonStyle(.borderless)
        }
        .padding(14)
        .frame(width: 320)
        .disabled(false)
    }

    private func showMain(_ item: SidebarItem?) {
        if let item { store.selection = item }
        openWindow(id: "main")
        NSApp.activate(ignoringOtherApps: true)
    }
}
