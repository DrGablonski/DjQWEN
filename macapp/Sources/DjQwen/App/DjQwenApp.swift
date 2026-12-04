import AppKit
import SwiftUI

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let store = AppStore()
    private let keyMonitor = KeyMonitor()

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)        // Dock-Icon + Fenster, dazu Menueleiste
        keyMonitor.install { [weak self] in self?.store.togglePlay() }
        store.start()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false                                       // Fenster zu = Steuerung bleibt in der Menueleiste
    }

    func applicationWillTerminate(_ notification: Notification) {
        keyMonitor.uninstall()
        store.sidecar.shutdownNow()                 // Kindprozess mitnehmen
    }
}

@main
struct DjQwenApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @AppStorage(AppConfig.Key.appearance) private var appearance = AppearanceMode.dark.rawValue

    private var colorScheme: ColorScheme? {
        (AppearanceMode(rawValue: appearance) ?? .dark).colorScheme
    }

    var body: some Scene {
        Window("DjQwen", id: "main") {
            RootView()
                .environment(delegate.store)
                .tint(Theme.accent)
                .preferredColorScheme(colorScheme)
        }
        .defaultSize(width: 1180, height: 760)
        .windowResizability(.contentMinSize)
        .windowStyle(.hiddenTitleBar)
        .commands {
            PlaybackCommands(store: delegate.store)
            AppNavigationCommands(store: delegate.store)
            CommandGroup(replacing: .newItem) {}
        }

        MenuBarExtra {
            MenuBarView()
                .environment(delegate.store)
                .tint(Theme.accent)
                .preferredColorScheme(colorScheme)
        } label: {
            Image(nsImage: AppResources.trayIcon)
        }
        .menuBarExtraStyle(.window)
    }
}

/// Menue „Wiedergabe“ + Navigation mit Tastaturkuerzeln (Leertaste: siehe KeyMonitor).
@MainActor
struct PlaybackCommands: Commands {
    let store: AppStore

    var body: some Commands {
        CommandMenu("Wiedergabe") {
            Button("Wiedergabe/Pause") { store.togglePlay() }
            Button("Nächster Titel") { store.next() }
                .keyboardShortcut(.rightArrow, modifiers: .command)
            Button("Vorheriger Titel") { store.previous() }
                .keyboardShortcut(.leftArrow, modifiers: .command)
            Divider()
            Button("10 s vor") { store.skip(by: 10) }
                .keyboardShortcut(.rightArrow, modifiers: [.command, .shift])
            Button("10 s zurück") { store.skip(by: -10) }
                .keyboardShortcut(.leftArrow, modifiers: [.command, .shift])
            Divider()
            Button("Lauter") { store.setVolume(store.volume + 10) }
                .keyboardShortcut(.upArrow, modifiers: .command)
            Button("Leiser") { store.setVolume(store.volume - 10) }
                .keyboardShortcut(.downArrow, modifiers: .command)
            Divider()
            Button("Zufall an/aus") { store.toggleShuffle() }
                .keyboardShortcut("s", modifiers: [.command, .option])
            Button("Wiederholen umschalten") { store.cycleRepeat() }
                .keyboardShortcut("r", modifiers: [.command, .option])
            Button("DJ-Modus an/aus") { store.setDJMode(!store.djMode) }
                .keyboardShortcut("d", modifiers: [.command, .option])
        }
        CommandGroup(after: .sidebar) {
            Divider()
            Button("Suchen") { store.focusSearch() }
                .keyboardShortcut("f", modifiers: .command)
            Button("Jetzt läuft") { store.selection = .nowPlaying }
                .keyboardShortcut("1", modifiers: .command)
            Button("Frag DjQwen") { store.selection = .ask }
                .keyboardShortcut("k", modifiers: .command)
        }
    }
}

/// ⌘, öffnet die Einstellungen im Hauptfenster (kein separates Einstellungsfenster);
/// ⌃⌘S klappt die Seitenleiste ein/aus.
@MainActor
struct AppNavigationCommands: Commands {
    let store: AppStore
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(replacing: .appSettings) {
            Button("Einstellungen …") {
                store.selection = .settings
                openWindow(id: "main")
                NSApp.activate(ignoringOtherApps: true)
            }
            .keyboardShortcut(",", modifiers: .command)
        }
        CommandGroup(before: .sidebar) {
            Button("Seitenleiste ein-/ausblenden") {
                NotificationCenter.default.post(name: .toggleSidebar, object: nil)
            }
            .keyboardShortcut("s", modifiers: [.command, .control])
        }
    }
}
