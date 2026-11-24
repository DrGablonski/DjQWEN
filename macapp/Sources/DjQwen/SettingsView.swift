import AppKit
import Foundation
import ServiceManagement
import SwiftUI

/// Einstellungs-Fenster (Apfel-Komma): Musikquelle, Baer, System.
/// Geaendert wird erst bei „Speichern“; danach startet der von uns erzeugte
/// Sidecar neu, damit der Kern die neuen Werte wirklich liest. Bei einem
/// extern gestarteten Kern koennen wir das nicht – gelber Hinweis.
struct SettingsView: View {
    @EnvironmentObject var app: AppModel

    @State private var jellyfinURL = ""
    @State private var jellyfinKey = ""
    @State private var baerEnabled = true
    @State private var loginItem = false
    @State private var testing = false
    @State private var note = ""
    @State private var noteIsError = false

    private let defaults = UserDefaults.standard

    var body: some View {
        Form {
            if case .ready = app.connection, !app.sidecar.startedOwnProcess {
                Section {
                    Label("Extern gestarteter Kern – bitte neu starten, damit die Einstellungen wirken",
                          systemImage: "exclamationmark.triangle.fill")
                        .font(.callout)
                        .foregroundStyle(.yellow)
                }
            }

            Section("Musikquelle") {
                TextField("Jellyfin-URL", text: $jellyfinURL, prompt: Text("http://rechner:8096"))
                    .textFieldStyle(.roundedBorder)
                    .autocorrectionDisabled()
                SecureField("API-Key", text: $jellyfinKey)
                    .textFieldStyle(.roundedBorder)
                HStack(spacing: 10) {
                    Button("Verbindung testen") { testConnection() }
                        .disabled(testing || jellyfinURL.isEmpty)
                    if testing { ProgressView().controlSize(.small) }
                    Spacer()
                }
            }

            Section("Bär") {
                Toggle("Baer-Buehne (tanzender Baer-DJ im Player)", isOn: $baerEnabled)
            }

            Section("System") {
                Toggle(isOn: Binding(get: { loginItem }, set: { setLoginItem($0) })) {
                    Text("DjQwen beim Anmelden starten")
                }
                HStack {
                    Text("Port (Kern)")
                    Spacer()
                    Text("\(DQ.port)")
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                        .textSelection(.enabled)
                }
                Button("Log öffnen") {
                    NSWorkspace.shared.open(URL(fileURLWithPath: DQ.logPath))
                }
            }

            Section {
                HStack(alignment: .center) {
                    Button("Speichern") { save() }
                        .keyboardShortcut("s", modifiers: .command)
                    Spacer()
                    if !note.isEmpty {
                        Text(note)
                            .font(.caption)
                            .multilineTextAlignment(.trailing)
                            .foregroundStyle(noteIsError ? Color.orange : Color.secondary)
                            .frame(maxWidth: 260)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .frame(width: 480)
        .onAppear(perform: reload)
    }

    // --------------------------------------------------------------- Aktionen
    private func reload() {
        jellyfinURL = defaults.string(forKey: DQ.defaultsJellyfinURL) ?? ""
        jellyfinKey = defaults.string(forKey: DQ.defaultsJellyfinKey) ?? ""
        baerEnabled = defaults.object(forKey: DQ.defaultsBaerEnabled) as? Bool ?? true
        loginItem = SMAppService.mainApp.status == .enabled
    }

    private func save() {
        defaults.set(jellyfinURL.trimmingCharacters(in: .whitespacesAndNewlines),
                     forKey: DQ.defaultsJellyfinURL)
        defaults.set(jellyfinKey, forKey: DQ.defaultsJellyfinKey)
        defaults.set(baerEnabled, forKey: DQ.defaultsBaerEnabled)
        app.sidecar.restartSidecar()
        noteIsError = !app.sidecar.startedOwnProcess
        note = app.sidecar.startedOwnProcess
            ? "Gespeichert – Kern neu gestartet."
            : "Gespeichert – externer Kern, bitte manuell neu starten."
    }

    /// Anmeldestart an/aus; ein Fehler (z. B. nicht installierte App) wird
    /// nur getoastet und der Schalter auf den echten Zustand zurueckgezogen.
    private func setLoginItem(_ on: Bool) {
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            loginItem = on
            noteIsError = false
            note = on ? "DjQwen startet beim Anmelden." : "Anmeldestart abgeschaltet."
        } catch {
            loginItem = SMAppService.mainApp.status == .enabled
            noteIsError = true
            note = "Anmeldestart: \(error.localizedDescription)"
        }
    }

    /// Der Auftrag lautet: GET <url>/web/index.html#!/home mit Header
    /// X-Emby-Token – das Fragment sendet URLSession ohnehin nicht mit.
    /// Status != 0 gilt als erreichbar, 401 als „Schluessel falsch“, Timeout 4 s.
    private func testConnection() {
        var base = jellyfinURL.trimmingCharacters(in: .whitespacesAndNewlines)
        while base.hasSuffix("/") { base = String(base.dropLast()) }
        guard !base.isEmpty, URL(string: base) != nil, URL(string: base + "/web/index.html") != nil
        else {
            noteIsError = true
            note = "Ungueltige URL."
            return
        }
        testing = true
        note = ""
        var req = URLRequest(url: URL(string: base + "/web/index.html")!, timeoutInterval: 4)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        if !jellyfinKey.isEmpty { req.setValue(jellyfinKey, forHTTPHeaderField: "X-Emby-Token") }
        URLSession.shared.dataTask(with: req) { _, resp, err in
            let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
            let message: String
            let isError: Bool
            if let err {
                message = "Nicht erreichbar: \(err.localizedDescription)"
                isError = true
            } else if code == 401 {
                message = "Server erreichbar, aber Schluessel falsch (HTTP 401)"
                isError = true
            } else if code != 0 {
                message = "Server erreichbar (HTTP \(code))"
                isError = false
            } else {
                message = "Nicht erreichbar"
                isError = true
            }
            DispatchQueue.main.async {
                testing = false
                note = message
                noteIsError = isError
            }
        }.resume()
    }
}
