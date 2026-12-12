import Observation
import SwiftUI

/// Reiner Oberflaechenzustand, den der AppStore nicht kennen muss: welches Blatt offen ist
/// und die letzte Suche (die Seite wird beim Wechsel in der Seitenleiste neu aufgebaut).
@Observable
@MainActor
final class UIRouter {
    enum Sheet: String, Identifiable {
        case onboarding, seed
        var id: String { rawValue }
    }

    static let shared = UIRouter()

    var sheet: Sheet?
    var settingsTab: SettingsView.Tab = .general

    func settings(_ tab: SettingsView.Tab, in store: AppStore) {
        settingsTab = tab
        store.selection = .settings
    }
    @ObservationIgnored var lastSearch: (query: String, results: SearchResults)?

    static let onboardingDoneKey = "ui.onboardingDone"
}

/// DJ-Start: Ohne laufenden oder wartenden Titel waehlt erst der Mensch einen Startpunkt.
@MainActor
enum DJStart {
    static func toggle(_ store: AppStore) {
        if store.djMode {
            store.setDJMode(false)
        } else if store.track == nil && store.queue.items.isEmpty {
            UIRouter.shared.sheet = .seed
        } else {
            store.setDJMode(true)
        }
    }

    static func start(with track: Track, store: AppStore) {
        store.play(track, when: .radio)
    }
}
