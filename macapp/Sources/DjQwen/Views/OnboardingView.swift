import AppKit
import SwiftUI

/// Ersteinrichtung: alle Dienste sind freiwillig. Eingaben werden je Schritt gespeichert,
/// der Kern startet hoechstens einmal neu – vor der Audio-Pruefung.
struct OnboardingView: View {
    private enum Step: Int, CaseIterable {
        case welcome, jellyfin, llm, voice, audio, wish

        var title: String {
            switch self {
            case .welcome: return "Willkommen bei DjQwen"
            case .jellyfin: return "Deine Musiksammlung"
            case .llm: return "Die KI"
            case .voice: return "Die DJ-Stimme"
            case .audio: return "Hörst du was?"
            case .wish: return "Dein erster Musikwunsch"
            }
        }
    }

    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss

    @State private var step = Step.welcome
    @State private var folder = UserDefaults.standard.string(forKey: "music.folder") ?? ""
    @State private var jellyfinURL = AppConfig.jellyfinURL
    @State private var jellyfinKey = Keychain.get(Keychain.Account.jellyfinKey) ?? ""
    @State private var llmURL = AppConfig.activeLLMProfile?.baseURL ?? LLMProfile().baseURL
    @State private var llmModel = AppConfig.activeLLMProfile?.model ?? ""
    @State private var llmKey = AppConfig.activeLLMProfile.flatMap { Keychain.get($0.keychainAccount) } ?? ""
    @State private var piperBin = UserDefaults.standard.string(forKey: AppConfig.Key.piperBin) ?? ""
    @State private var piperVoice = UserDefaults.standard.string(forKey: AppConfig.Key.piperVoice) ?? ""
    @State private var dirty = false
    @State private var problem: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(step.title).display(30, weight: .medium)
            ProgressView(value: Double(step.rawValue), total: Double(Step.allCases.count - 1))
                .tint(Theme.accent)
                .accessibilityLabel("Schritt \(step.rawValue + 1) von \(Step.allCases.count)")

            content.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)

            if let problem { SettingsNote(text: problem, isError: true) }

            HStack {
                Button(step == .wish ? "Schließen" : "Einrichtung überspringen") { finish() }
                    .keyboardShortcut(.cancelAction)
                Spacer()
                if step != .welcome {
                    Button("Zurück") { move(-1) }
                }
                if step != .wish {
                    Button("Weiter") { advance() }
                        .keyboardShortcut(.defaultAction)
                        .buttonStyle(.borderedProminent)
                        .tint(Theme.accent)
                }
            }
        }
        .padding(26)
        .frame(width: 600, height: 540)
    }

    @ViewBuilder
    private var content: some View {
        switch step {
        case .welcome:
            VStack(alignment: .leading, spacing: 12) {
                Text("In wenigen Schritten ist alles bereit. Jeder Dienst ist freiwillig – "
                     + "was fehlt, lässt du leer und holst es später in den Einstellungen nach.")
                Label("Jellyfin: deine eigene Sammlung", systemImage: "square.stack")
                Label("KI: freie Wünsche und Moderation", systemImage: "brain")
                Label("Stimme: gesprochene Ansagen", systemImage: "waveform")
            }
        case .jellyfin:
            form("Ohne Jellyfin spielt DjQwen aus den übrigen Quellen. Der Schlüssel liegt im Schlüsselbund.") {
                TextField("Server-URL", text: $jellyfinURL, prompt: Text("http://jellyfin.local:8096"))
                    .autocorrectionDisabled()
                SecureField("API-Schlüssel", text: $jellyfinKey)
                fileField("Lokale Musik", text: $folder, directory: true)
            }
        case .llm:
            form("Ein OpenAI-kompatibler Server (z. B. Ollama oder LM Studio). Ohne Modellname bleibt "
                 + "die KI aus; Ansagen kommen dann aus Vorlagen.") {
                TextField("Basis-URL", text: $llmURL).autocorrectionDisabled()
                TextField("Modell", text: $llmModel, prompt: Text("z. B. qwen2.5:14b")).autocorrectionDisabled()
                SecureField("API-Schlüssel (falls nötig)", text: $llmKey)
            }
        case .voice:
            form("Leer lassen sucht Piper und die deutsche Standardstimme automatisch. "
                 + "Ohne Piper entfallen gesprochene Ansagen.") {
                fileField("Piper-Programm", text: $piperBin)
                fileField("Stimme (.onnx)", text: $piperVoice)
            }
        case .audio:
            VStack(alignment: .leading, spacing: 12) {
                Text("DjQwen nutzt das Standard-Ausgabegerät deines Macs. Das hat der Kern gefunden:")
                if store.isOnline {
                    ForEach(store.health.entries) { entry in
                        HStack(spacing: 8) {
                            HealthDot(status: entry.status)
                            Text(entry.name).frame(width: 110, alignment: .leading)
                            Text(statusText(entry.status))
                                .foregroundStyle(.secondary)
                                .lineLimit(2)
                        }
                    }
                    VolumeControl()
                } else {
                    CoreUnavailableView()
                }
            }
        case .wish:
            TrackSeedSearch { track in
                store.play(track, when: .now)
                store.selection = .nowPlaying
                finish()
            }
        }
    }

    private func form<C: View>(_ note: String, @ViewBuilder fields: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(note).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Form { fields() }
                .formStyle(.grouped)
                .scrollContentBackground(.hidden)
        }
    }

    private func fileField(_ title: String, text: Binding<String>, directory: Bool = false) -> some View {
        HStack {
            TextField(title, text: text, prompt: Text("automatisch")).autocorrectionDisabled()
            Button("Wählen …") {
                let panel = NSOpenPanel()
                panel.canChooseDirectories = directory
                panel.canChooseFiles = !directory
                panel.showsHiddenFiles = true
                if panel.runModal() == .OK, let url = panel.url { text.wrappedValue = url.path }
            }
        }
    }

    private func statusText(_ s: HealthStatus) -> String {
        if !s.detail.isEmpty { return s.detail }
        switch s.ok {
        case .some(true): return "bereit"
        case .some(false): return "nicht erreichbar"
        case .none: return "nicht eingerichtet oder unbekannt"
        }
    }

    private func move(_ delta: Int) {
        problem = nil
        if let s = Step(rawValue: step.rawValue + delta) { step = s }
    }

    private func advance() {
        guard save() else { return }
        if step == .voice, dirty {
            store.sidecar.restart()
            dirty = false
        }
        move(1)
    }

    private func finish() {
        // Schon gespeicherte Eingaben sollen auch bei vorzeitigem Schliessen wirken.
        if dirty { store.sidecar.restart() }
        UserDefaults.standard.set(true, forKey: UIRouter.onboardingDoneKey)
        dismiss()
    }

    /// Speichert den aktuellen Schritt; false = Schluesselbund verweigert.
    private func save() -> Bool {
        let trim = { (s: String) in s.trimmingCharacters(in: .whitespacesAndNewlines) }
        var stored = true
        switch step {
        case .jellyfin:
            if folder != (UserDefaults.standard.string(forKey: "music.folder") ?? "") {
                UserDefaults.standard.set(folder, forKey: "music.folder")
                dirty = true
            }
            var url = trim(jellyfinURL)
            while url.hasSuffix("/") { url.removeLast() }
            let oldKey = Keychain.get(Keychain.Account.jellyfinKey) ?? ""
            if url != AppConfig.jellyfinURL || jellyfinKey != oldKey {
                stored = Keychain.set(jellyfinKey.isEmpty ? nil : jellyfinKey, for: Keychain.Account.jellyfinKey)
                guard stored else { problem = "Jellyfin-Schlüssel konnte nicht gespeichert werden."; return false }
                AppConfig.jellyfinURL = url
                dirty = true
            }
        case .llm:
            let model = trim(llmModel)
            guard !model.isEmpty else { break }
            var list = AppConfig.llmProfiles
            var profile = AppConfig.activeLLMProfile ?? LLMProfile()
            let oldKey = Keychain.get(profile.keychainAccount) ?? ""
            if list.contains(where: { $0.id == profile.id }), profile.model == model,
               profile.baseURL == trim(llmURL), oldKey == llmKey { break }
            if list.isEmpty { profile.name = "Standard" }
            profile.model = model
            profile.baseURL = trim(llmURL)
            if let i = list.firstIndex(where: { $0.id == profile.id }) { list[i] = profile } else { list.append(profile) }
            stored = Keychain.set(llmKey, for: profile.keychainAccount)
            guard stored else { problem = "KI-Schlüssel konnte nicht gespeichert werden."; return false }
            AppConfig.llmProfiles = list
            AppConfig.activeLLMProfileID = profile.id
            dirty = true
        case .voice:
            let d = UserDefaults.standard
            for (value, key) in [(piperBin, AppConfig.Key.piperBin), (piperVoice, AppConfig.Key.piperVoice)] {
                let v = trim(value)
                guard v != (d.string(forKey: key) ?? "") else { continue }
                if v.isEmpty { d.removeObject(forKey: key) } else { d.set(v, forKey: key) }
                dirty = true
            }
        default:
            break
        }
        problem = stored ? nil : "Schlüssel konnte nicht im Schlüsselbund gespeichert werden."
        return stored
    }
}
