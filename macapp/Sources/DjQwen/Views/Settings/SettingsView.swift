import AppKit
import ServiceManagement
import SwiftUI

/// Einstellungen als Seite im Hauptfenster (Sidebar „Einstellungen“, ⌘,):
/// Serifen-Titel, Kapsel-Reiter, darunter die gruppierten Formulare.
struct SettingsView: View {
    enum Tab: Hashable { case general, jellyfin, llm, dj, paths }
    @State private var router = UIRouter.shared
    private var tab: Tab { router.settingsTab }

    var body: some View {
        VStack(spacing: 0) {
            PageHeader("Einstellungen", subtitle: "Darstellung, Quellen, KI und DJ") {
                CapsulePicker(items: [
                    (Tab.general, "Allgemein"),
                    (Tab.jellyfin, "Jellyfin"),
                    (Tab.llm, "KI"),
                    (Tab.dj, "DJ"),
                    (Tab.paths, "Kern & Pfade"),
                ], selection: $router.settingsTab)
            }
            Group {
                switch tab {
                case .general: GeneralSettings()
                case .jellyfin: JellyfinSettings()
                case .llm: LLMSettings()
                case .dj: DJSettings()
                case .paths: PathSettings()
                }
            }
            .id(tab)
            .transition(.opacity)
            .scrollContentBackground(.hidden)
            .frame(maxWidth: 780, maxHeight: .infinity)
            .padding(.horizontal, Theme.pageInset - 10)
            .frame(maxWidth: .infinity)
        }
        .animation(.easeOut(duration: 0.18), value: tab)
    }
}

/// Hinweiszeile unter Formularen.
struct SettingsNote: View {
    let text: String
    let isError: Bool

    var body: some View {
        Label(text, systemImage: isError ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
            .font(.callout)
            .foregroundStyle(isError ? Color.orange : Color.green)
    }
}

// MARK: - Allgemein

struct GeneralSettings: View {
    @Environment(AppStore.self) private var store
    @AppStorage(AppConfig.Key.appearance) private var appearance = AppearanceMode.dark.rawValue
    @AppStorage(AppConfig.Key.showBaer) private var showBaer = true
    @State private var loginItem = SMAppService.mainApp.status == .enabled
    @State private var note: String?
    @State private var noteIsError = false

    var body: some View {
        Form {
            Section("Darstellung") {
                Picker("Erscheinungsbild", selection: $appearance) {
                    ForEach(AppearanceMode.allCases) { mode in
                        Text(mode.label).tag(mode.rawValue)
                    }
                }
                Toggle("Bär-Bühne in „Jetzt läuft“ zeigen", isOn: $showBaer)
            }
            Section("Einrichtung") {
                Button("Ersteinrichtung öffnen …") { UIRouter.shared.sheet = .onboarding }
            }
            Section("System") {
                Toggle("DjQwen beim Anmelden starten", isOn: Binding(get: { loginItem }, set: { setLoginItem($0) }))
            }
            Section("Diagnose") {
                LabeledContent("Kern") {
                    HStack(spacing: 6) {
                        ConnectionIndicator()
                        Text(store.sidecar.statusText).foregroundStyle(.secondary)
                    }
                }
                ForEach(store.health.entries) { entry in
                    LabeledContent(entry.name) {
                        HStack(spacing: 6) {
                            HealthDot(status: entry.status)
                            Text(healthText(entry.status)).foregroundStyle(.secondary)
                        }
                    }
                }
                HStack {
                    Button("Kern neu starten") { store.sidecar.restart() }
                    Button("Log öffnen") { store.sidecar.openLog() }
                }
            }
            if let note {
                SettingsNote(text: note, isError: noteIsError)
            }
        }
        .formStyle(.grouped)
    }

    private func healthText(_ s: HealthStatus) -> String {
        if !s.detail.isEmpty { return s.detail }
        switch s.ok {
        case .some(true): return "ok"
        case .some(false): return "Fehler"
        case .none: return "unbekannt"
        }
    }

    private func setLoginItem(_ on: Bool) {
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            loginItem = on
            note = on ? "DjQwen startet beim Anmelden." : "Anmeldestart aus."
            noteIsError = false
        } catch {
            loginItem = SMAppService.mainApp.status == .enabled
            note = "Anmeldestart: \(error.localizedDescription)"
            noteIsError = true
        }
    }
}

// MARK: - Jellyfin

struct JellyfinSettings: View {
    @Environment(AppStore.self) private var store
    @State private var url = AppConfig.jellyfinURL
    @State private var key = Keychain.get(Keychain.Account.jellyfinKey) ?? ""
    @State private var testing = false
    @State private var note: String?
    @State private var noteIsError = false

    var body: some View {
        Form {
            Section {
                TextField("Server-URL", text: $url, prompt: Text("http://jellyfin.local:8096"))
                    .autocorrectionDisabled()
                SecureField("API-Schlüssel", text: $key, prompt: Text("Jellyfin → Dashboard → API-Schlüssel"))
            } header: {
                Text("Jellyfin-Server")
            } footer: {
                Text("Der Schlüssel liegt im macOS-Schlüsselbund und wird dem Kern beim Start übergeben.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Section {
                HStack {
                    Button("Verbindung testen") { Task { await test() } }
                        .disabled(testing || url.trimmingCharacters(in: .whitespaces).isEmpty)
                    if testing { ProgressView().controlSize(.small) }
                    Spacer()
                    Button("Speichern & Kern neu starten") { save() }
                        .keyboardShortcut("s", modifiers: .command)
                        .buttonStyle(.borderedProminent)
                }
                if let note {
                    SettingsNote(text: note, isError: noteIsError)
                }
            }
        }
        .formStyle(.grouped)
    }

    private var cleanURL: String {
        var s = url.trimmingCharacters(in: .whitespacesAndNewlines)
        while s.hasSuffix("/") { s.removeLast() }
        return s
    }

    private func save() {
        let ok = Keychain.set(key.isEmpty ? nil : key, for: Keychain.Account.jellyfinKey)
        if !ok {
            note = "Schlüssel konnte nicht im Schlüsselbund gespeichert werden."
            noteIsError = true
            return
        }
        AppConfig.jellyfinURL = cleanURL
        store.sidecar.restart()
        note = store.sidecar.isExternal
            ? "Gespeichert – externer Kern, bitte selbst neu starten."
            : "Gespeichert – Kern startet neu."
        noteIsError = false
    }

    /// Direkt gegen Jellyfin: GET /System/Info mit X-Emby-Token (4 s Timeout).
    private func test() async {
        guard let base = URL(string: cleanURL), base.scheme != nil else {
            note = "Ungültige URL."
            noteIsError = true
            return
        }
        testing = true
        defer { testing = false }
        var req = URLRequest(url: base.appendingPathComponent("System/Info"), timeoutInterval: 4)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        if !key.isEmpty { req.setValue(key, forHTTPHeaderField: "X-Emby-Token") }
        do {
            let (data, resp) = try await URLSession.shared.data(for: req)
            let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
            switch code {
            case 200:
                var name = ""
                if let obj = try? JSONDecoder().decode([String: JSONValue].self, from: data) {
                    let server = obj["ServerName"]?.stringValue ?? ""
                    let version = obj["Version"]?.stringValue ?? ""
                    name = [server, version.isEmpty ? "" : "v\(version)"].filter { !$0.isEmpty }.joined(separator: " ")
                }
                note = name.isEmpty ? "Verbunden." : "Verbunden mit \(name)."
                noteIsError = false
            case 401, 403:
                note = "Server erreichbar, aber der Schlüssel wird abgelehnt (HTTP \(code))."
                noteIsError = true
            default:
                note = "Unerwartete Antwort (HTTP \(code))."
                noteIsError = true
            }
        } catch {
            note = "Nicht erreichbar: \(error.localizedDescription)"
            noteIsError = true
        }
    }
}
