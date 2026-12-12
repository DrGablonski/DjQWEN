import AppKit
import SwiftUI

// MARK: - KI / LLM-Profile

/// OpenAI-kompatible Profile; Schluessel je Profil im Schluesselbund.
/// Das aktive Profil geht beim Kern-Start als Env an den Kern.
struct LLMSettings: View {
    @Environment(AppStore.self) private var store
    @State private var profiles: [LLMProfile] = AppConfig.llmProfiles
    @State private var activeID: String = AppConfig.activeLLMProfile?.id ?? ""
    @State private var selectedID: String?
    @State private var keys: [String: String] = [:]
    @State private var note: String?
    @State private var noteIsError = false

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            VStack(spacing: 0) {
                List(selection: $selectedID) {
                    ForEach(profiles) { p in
                        HStack {
                            Text(p.name)
                            Spacer()
                            if p.id == activeID {
                                Image(systemName: "checkmark.circle.fill").foregroundStyle(Theme.accent)
                            }
                        }
                        .tag(p.id)
                    }
                }
                .listStyle(.bordered)
                HStack(spacing: 4) {
                    Button { addProfile() } label: { Image(systemName: "plus") }
                    Button { removeSelected() } label: { Image(systemName: "minus") }
                        .disabled(selectedID == nil)
                    Spacer()
                }
                .buttonStyle(.borderless)
                .padding(6)
            }
            .frame(width: 170)
            .padding(.leading, 16)
            .padding(.vertical, 16)

            editor
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .onAppear {
            if selectedID == nil { selectedID = profiles.first?.id }
            for p in profiles where keys[p.id] == nil {
                keys[p.id] = Keychain.get(p.keychainAccount) ?? ""
            }
        }
    }

    @ViewBuilder
    private var editor: some View {
        if let id = selectedID, let idx = profiles.firstIndex(where: { $0.id == id }) {
            Form {
                Section("Profil") {
                    TextField("Name", text: $profiles[idx].name)
                    TextField("Basis-URL", text: $profiles[idx].baseURL, prompt: Text("https://api.example.com/v1"))
                        .autocorrectionDisabled()
                    TextField("Modell", text: $profiles[idx].model, prompt: Text("z. B. qwen2.5:14b"))
                        .autocorrectionDisabled()
                    SecureField("API-Schlüssel", text: Binding(
                        get: { keys[id] ?? "" },
                        set: { keys[id] = $0 }))
                    Toggle("Aktives Profil", isOn: Binding(
                        get: { activeID == id },
                        set: { if $0 { activeID = id } }))
                }
                Section {
                    HStack {
                        Spacer()
                        Button("Speichern & Kern neu starten") { save() }
                            .buttonStyle(.borderedProminent)
                    }
                    if let note { SettingsNote(text: note, isError: noteIsError) }
                }
            }
            .formStyle(.grouped)
        } else {
            ContentUnavailableView {
                Label("Kein LLM-Profil", systemImage: "brain")
            } description: {
                Text("Lege ein Profil für einen OpenAI-kompatiblen Server an (z. B. Ollama, LM Studio, OpenRouter).")
            } actions: {
                Button("Profil anlegen") { addProfile() }
            }
        }
    }

    private func addProfile() {
        var p = LLMProfile()
        p.name = profiles.isEmpty ? "Standard" : "Profil \(profiles.count + 1)"
        profiles.append(p)
        keys[p.id] = ""
        selectedID = p.id
        if activeID.isEmpty { activeID = p.id }
    }

    private func removeSelected() {
        guard let id = selectedID, let p = profiles.first(where: { $0.id == id }) else { return }
        Keychain.delete(p.keychainAccount)
        profiles.removeAll { $0.id == id }
        keys[id] = nil
        if activeID == id { activeID = profiles.first?.id ?? "" }
        selectedID = profiles.first?.id
        AppConfig.llmProfiles = profiles
        AppConfig.activeLLMProfileID = activeID.isEmpty ? nil : activeID
        store.sidecar.restart()
    }

    private func save() {
        var failed = false
        for p in profiles {
            if !Keychain.set(keys[p.id], for: p.keychainAccount) { failed = true }
        }
        if failed {
            note = "Mindestens ein Schlüssel konnte nicht gespeichert werden."
            noteIsError = true
            return
        }
        AppConfig.llmProfiles = profiles
        AppConfig.activeLLMProfileID = activeID.isEmpty ? nil : activeID
        store.sidecar.restart()
        note = "Gespeichert – Kern startet mit dem aktiven Profil neu."
        noteIsError = false
    }
}

// MARK: - DJ (serverseitige Einstellungen ueber GET/PATCH /settings)

/// Schluessel in `/settings` (Kern: djqwen/config.py RUNTIME_KEYS): moderation_enabled (bool),
/// moderation_every (int, Ansage alle N Uebergaenge), crossfade_seconds (number),
/// cache_limit_bytes (int).
enum ServerSettingKey {
    static let moderationEnabled = "moderation_enabled"
    static let moderationEvery = "moderation_every"
    static let crossfadeSeconds = "crossfade_seconds"
    static let cacheLimitBytes = "cache_limit_bytes"
}

struct DJSettings: View {
    @Environment(AppStore.self) private var store
    @State private var loaded = false
    @State private var loadError: String?
    @State private var moderation = true
    @State private var style = "normal"
    @State private var every: Int = 1
    @State private var crossfade: Double = 6
    @State private var cacheLimitGB: Double = 10
    @State private var note: String?
    @State private var noteIsError = false

    var body: some View {
        CoreGate {
            Form {
                if let loadError {
                    SettingsNote(text: "Einstellungen nicht geladen: \(loadError)", isError: true)
                }
                Section("Moderation") {
                    Toggle("DjQwen moderiert zwischen den Titeln", isOn: $moderation)
                    Picker("Moderationsstil", selection: $style) {
                        Text("Ausgewogen").tag("normal")
                        Text("Ruhig").tag("ruhig")
                        Text("Energisch").tag("energisch")
                        Text("Kurz").tag("kurz")
                    }
                    .disabled(!moderation)
                    Stepper(value: $every, in: 1...10) {
                        Text(every == 1 ? "Bei jedem Übergang" : "Bei jedem \(every). Übergang")
                    }
                    .disabled(!moderation)
                }
                Section("Übergänge") {
                    LabeledContent("Crossfade") {
                        HStack {
                            Slider(value: $crossfade, in: 0...15, step: 0.5)
                                .frame(width: 220)
                            Text(String(format: "%.1f s", crossfade))
                                .monospacedDigit()
                                .frame(width: 50, alignment: .trailing)
                        }
                    }
                }
                Section("Cache") {
                    LabeledContent("Dauer-Cache-Limit") {
                        HStack {
                            Slider(value: $cacheLimitGB, in: 1...200, step: 1)
                                .frame(width: 220)
                            Text("\(Int(cacheLimitGB)) GB")
                                .monospacedDigit()
                                .frame(width: 60, alignment: .trailing)
                        }
                    }
                    LabeledContent("Belegt", value: formatBytes(store.cacheBytes))
                }
                Section {
                    HStack {
                        Button("Neu laden") { Task { await load() } }
                        Spacer()
                        Button("Übernehmen") { Task { await apply() } }
                            .buttonStyle(.borderedProminent)
                            .disabled(!loaded)
                    }
                    if let note { SettingsNote(text: note, isError: noteIsError) }
                }
            }
            .formStyle(.grouped)
            .task { await load() }
        }
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            let s = try await api.settings()
            moderation = s[ServerSettingKey.moderationEnabled]?.boolValue ?? moderation
            style = s["moderation_style"]?.stringValue ?? style
            every = s[ServerSettingKey.moderationEvery]?.intValue ?? every
            crossfade = s[ServerSettingKey.crossfadeSeconds]?.doubleValue ?? crossfade
            if let bytes = s[ServerSettingKey.cacheLimitBytes]?.doubleValue, bytes > 0 {
                cacheLimitGB = (bytes / 1_000_000_000).rounded()
            }
            loaded = true
            loadError = nil
        } catch {
            loadError = error.localizedDescription
            loaded = true      // trotzdem setzen erlauben
        }
    }

    private func apply() async {
        guard let api = store.api else { return }
        let changes: [String: JSONValue] = [
            "moderation_style": .string(style),
            ServerSettingKey.moderationEnabled: .bool(moderation),
            ServerSettingKey.moderationEvery: .number(Double(every)),
            ServerSettingKey.crossfadeSeconds: .number(crossfade),
            ServerSettingKey.cacheLimitBytes: .number(cacheLimitGB * 1_000_000_000),
        ]
        do {
            _ = try await api.patchSettings(changes)
            note = "Übernommen."
            noteIsError = false
        } catch {
            note = error.localizedDescription
            noteIsError = true
        }
    }
}

// MARK: - Kern & Pfade

struct PathSettings: View {
    @Environment(AppStore.self) private var store
    @State private var python = UserDefaults.standard.string(forKey: AppConfig.Key.python) ?? ""
    @State private var folder = UserDefaults.standard.string(forKey: "music.folder") ?? ""
    @State private var repo = UserDefaults.standard.string(forKey: AppConfig.Key.repo) ?? ""
    @State private var port = UserDefaults.standard.integer(forKey: AppConfig.Key.port)
    @State private var piperBin = UserDefaults.standard.string(forKey: AppConfig.Key.piperBin) ?? ""
    @State private var piperVoice = UserDefaults.standard.string(forKey: AppConfig.Key.piperVoice) ?? ""
    @State private var note: String?
    @State private var noteIsError = false

    var body: some View {
        Form {
            Section {
                pathField("Python-Interpreter", text: $python, placeholder: AppConfig.defaultPython, directory: false)
                pathField("DjQwen-Ordner (Arbeitsverzeichnis)", text: $repo, placeholder: AppConfig.defaultRepo,
                          directory: true)
                TextField("Port", value: $port, format: .number.grouping(.never),
                          prompt: Text(String(AppConfig.defaultPort)))
            } header: {
                Text("Python-Kern")
            } footer: {
                Text("Leer lassen, um den mitgelieferten Kern zu verwenden. Ohne eingebetteten Kern wird der lokale Python-Interpreter verwendet. "
                     + "Umgebungsvariablen DJQWEN_PYTHON/DJQWEN_REPO/DJQWEN_PORT haben Vorrang.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Section {
                pathField("Musikordner", text: $folder, placeholder: "Kein Ordner ausgewählt", directory: true)
            } header: {
                Text("Lokale Musik")
            } footer: {
                Text("Der Kern darf Musik in diesem Ordner und seinen Unterordnern suchen und abspielen.")
            }
            Section {
                pathField("Piper-Programm", text: $piperBin, placeholder: "piper (Homebrew/~/.local/bin wird gesucht)",
                          directory: false)
                pathField("Stimme (.onnx)", text: $piperVoice, placeholder: "Standard: de_DE-thorsten-medium",
                          directory: false)
            } header: {
                Text("DJ-Stimme (Piper)")
            } footer: {
                Text("Leer = automatisch. Ohne Piper kannst du Musik und Chat weiter nutzen. Gesprochene Ansagen entfallen.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Section {
                LabeledContent("Wirksam") {
                    VStack(alignment: .trailing, spacing: 2) {
                        Text(AppConfig.pythonPath).lineLimit(1).truncationMode(.middle)
                        Text("Port \(AppConfig.port)")
                    }
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                }
                LabeledContent("Log") {
                    Button(AppConfig.logFile.path) { store.sidecar.openLog() }
                        .buttonStyle(.link)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                HStack {
                    Spacer()
                    Button("Speichern & Kern neu starten") { save() }
                        .buttonStyle(.borderedProminent)
                }
                if let note { SettingsNote(text: note, isError: noteIsError) }
            }
        }
        .formStyle(.grouped)
    }

    private func pathField(_ title: String, text: Binding<String>, placeholder: String, directory: Bool) -> some View {
        HStack {
            TextField(title, text: text, prompt: Text(placeholder))
                .autocorrectionDisabled()
            Button("Wählen …") {
                let panel = NSOpenPanel()
                panel.canChooseFiles = !directory
                panel.canChooseDirectories = directory
                panel.allowsMultipleSelection = false
                panel.showsHiddenFiles = true
                if panel.runModal() == .OK, let url = panel.url {
                    text.wrappedValue = url.path
                }
            }
        }
    }

    private func save() {
        let d = UserDefaults.standard
        if port != 0 && !(1024...65535).contains(port) {
            note = "Port muss zwischen 1024 und 65535 liegen."
            noteIsError = true
            return
        }
        if folder != (d.string(forKey: "music.folder") ?? "") {
            d.set(folder, forKey: "music.folder")
        }
        let py = python.trimmingCharacters(in: .whitespacesAndNewlines)
        let rp = repo.trimmingCharacters(in: .whitespacesAndNewlines)
        if py.isEmpty { d.removeObject(forKey: AppConfig.Key.python) } else { d.set(py, forKey: AppConfig.Key.python) }
        if rp.isEmpty { d.removeObject(forKey: AppConfig.Key.repo) } else { d.set(rp, forKey: AppConfig.Key.repo) }
        for (value, key) in [(piperBin, AppConfig.Key.piperBin), (piperVoice, AppConfig.Key.piperVoice)] {
            let v = value.trimmingCharacters(in: .whitespacesAndNewlines)
            if v.isEmpty { d.removeObject(forKey: key) } else { d.set(v, forKey: key) }
        }
        if port == 0 {
            d.removeObject(forKey: AppConfig.Key.port)
        } else {
            d.set(port, forKey: AppConfig.Key.port)
        }
        if !FileManager.default.isExecutableFile(atPath: AppConfig.pythonPath) {
            note = "Achtung: \(AppConfig.pythonPath) ist nicht ausführbar."
            noteIsError = true
        } else {
            note = "Gespeichert – Kern startet neu."
            noteIsError = false
        }
        store.sidecar.restart()
    }
}
