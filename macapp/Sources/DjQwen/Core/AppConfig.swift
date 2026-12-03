import Foundation

/// Lokale App-Einstellungen (UserDefaults) – Pfade/Port des Kerns, Jellyfin-URL,
/// LLM-Profile. Geheimnisse liegen NICHT hier, sondern im Schluesselbund (Keychain).
/// Umgebungsvariablen DJQWEN_PYTHON / DJQWEN_REPO / DJQWEN_PORT ueberschreiben (Entwicklung).
enum AppConfig {
    enum Key {
        static let python = "core.python"
        static let repo = "core.repo"
        static let port = "core.port"
        static let childPID = "core.childPID"
        static let jellyfinURL = "jellyfin.url"
        static let llmProfiles = "llm.profiles"
        static let llmActiveProfile = "llm.activeProfile"
        static let appearance = "ui.appearance"
        static let showBaer = "ui.showBaer"
        static let piperBin = "tts.piperBin"
        static let piperVoice = "tts.piperVoice"
    }

    private static var env: [String: String] { ProcessInfo.processInfo.environment }
    private static var defaults: UserDefaults { .standard }

    static let defaultPort = 8765

    static var defaultRepo: String {
        (NSHomeDirectory() as NSString).appendingPathComponent("DjQwen")
    }

    static var defaultPython: String {
        (pythonRepo as NSString).appendingPathComponent(".venv/bin/python")
    }

    /// Repo-/Arbeitsverzeichnis des Kerns (cwd fuer `python -m djqwen`).
    static var pythonRepo: String {
        if let e = env["DJQWEN_REPO"], !e.isEmpty { return e }
        if let s = defaults.string(forKey: Key.repo), !s.isEmpty { return expand(s) }
        return defaultRepo
    }

    static var pythonPath: String {
        if let e = env["DJQWEN_PYTHON"], !e.isEmpty { return e }
        if let s = defaults.string(forKey: Key.python), !s.isEmpty { return expand(s) }
        return defaultPython
    }

    static var port: Int {
        if let e = env["DJQWEN_PORT"], let p = Int(e), p > 0 { return p }
        let p = defaults.integer(forKey: Key.port)
        return (1024...65535).contains(p) ? p : defaultPort
    }

    /// Token eines EXTERN gestarteten Kerns (nur Entwicklung: App haengt sich an).
    static var externalToken: String? {
        guard let t = env["DJQWEN_TOKEN"], !t.isEmpty else { return nil }
        return t
    }

    static var jellyfinURL: String {
        get { defaults.string(forKey: Key.jellyfinURL) ?? "" }
        set { defaults.set(newValue, forKey: Key.jellyfinURL) }
    }

    /// Piper-Programm (leer = im erweiterten PATH suchen) und Stimme (.onnx, leer = Kern-Default).
    static var piperBin: String {
        expand(defaults.string(forKey: Key.piperBin)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "")
    }

    static var piperVoice: String {
        expand(defaults.string(forKey: Key.piperVoice)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "")
    }

    /// PATH fuer den Kern: Finder/launchd starten Apps nur mit /usr/bin:/bin:/usr/sbin:/sbin,
    /// Homebrew-/pipx-Programme (piper, ffmpeg) laegen sonst ausserhalb.
    static func extendedPATH(_ current: String?) -> String {
        let home = NSHomeDirectory()
        let extra = ["/opt/homebrew/bin", "/usr/local/bin", home + "/.local/bin"]
        var parts = (current ?? "/usr/bin:/bin:/usr/sbin:/sbin").split(separator: ":").map(String.init)
        for dir in extra where !parts.contains(dir) { parts.append(dir) }
        return parts.joined(separator: ":")
    }

    static var logDirectory: URL {
        let lib = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask).first
            ?? URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent("Library")
        return lib.appendingPathComponent("Logs/DjQwen", isDirectory: true)
    }

    static var logFile: URL { logDirectory.appendingPathComponent("core.log") }

    static func expand(_ path: String) -> String {
        (path as NSString).expandingTildeInPath
    }

    // MARK: LLM-Profile

    static var llmProfiles: [LLMProfile] {
        get {
            guard let data = defaults.data(forKey: Key.llmProfiles),
                  let list = try? JSONDecoder().decode([LLMProfile].self, from: data)
            else { return [] }
            return list
        }
        set {
            if let data = try? JSONEncoder().encode(newValue) {
                defaults.set(data, forKey: Key.llmProfiles)
            }
        }
    }

    static var activeLLMProfileID: String? {
        get { defaults.string(forKey: Key.llmActiveProfile) }
        set { defaults.set(newValue, forKey: Key.llmActiveProfile) }
    }

    static var activeLLMProfile: LLMProfile? {
        let list = llmProfiles
        if let id = activeLLMProfileID, let p = list.first(where: { $0.id == id }) { return p }
        return list.first
    }
}

/// OpenAI-kompatibles LLM-Profil (der Schluessel liegt im Schluesselbund unter `keychainAccount`).
struct LLMProfile: Codable, Hashable, Identifiable, Sendable {
    var id: String = UUID().uuidString
    var name: String = "Neues Profil"
    var baseURL: String = "http://localhost:11434/v1"
    var model: String = ""

    var keychainAccount: String { "llm-api-key:\(id)" }
}
