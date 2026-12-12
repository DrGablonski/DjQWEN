import Foundation

/// Lokale App-Einstellungen (UserDefaults) – Pfade/Port des Kerns, Jellyfin-URL,
/// LLM-Profile. Geheimnisse liegen NICHT hier, sondern im Schluesselbund (Keychain).
/// Umgebungsvariablen DJQWEN_PYTHON / DJQWEN_REPO / DJQWEN_PORT ueberschreiben (Entwicklung).
///
/// Kern-Auswahl (Vorrangreihenfolge): eigener Interpreter (Env/Einstellung) >
/// gebuendelter Kern in der App (Contents/Resources/core) > Entwickler-Default
/// (~/DjQwen/.venv). Siehe SidecarManager.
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

    /// Der tatsächlich verwendete Interpreter oder Kern – inklusive des
    /// gebuendelten Kerns, damit Einstellungen und SidecarManager dasselbe zeigen.
    static var pythonPath: String {
        if let e = env["DJQWEN_PYTHON"], !e.isEmpty { return e }
        if let s = defaults.string(forKey: Key.python), !s.isEmpty { return expand(s) }
        if !hasCoreOverride, let bundled = bundledCoreExecutable { return bundled }
        return defaultPython
    }

    // MARK: Gebuendelter Kern (eingebettete App)

    /// Ordner des PyInstaller-Onedir-Bundles unter Contents/Resources/core
    /// (`djqwen-core`, `_internal/`, ffmpeg, voices/, Lizenzen.txt). nil, wenn die
    /// App nicht gebuendelt wurde (SwiftPM-Build, `swift run`, Entwickler-Start).
    static var bundledCoreDirectory: URL? {
        guard let res = Bundle.main.resourceURL else { return nil }
        let dir = res.appendingPathComponent("core", isDirectory: true)
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: dir.path, isDirectory: &isDir),
              isDir.boolValue else { return nil }
        return dir
    }

    /// Ausfuehrbare Binary des gebuendelten Kerns, falls vorhanden.
    static var bundledCoreExecutable: String? {
        guard let dir = bundledCoreDirectory else { return nil }
        let exe = dir.appendingPathComponent("djqwen-core").path
        return FileManager.default.isExecutableFile(atPath: exe) ? exe : nil
    }

    /// Gebuendelte Piper-Stimme (build-core.sh legt `voices/` in den Kern-Ordner).
    static var bundledVoicePath: String? {
        guard let dir = bundledCoreDirectory else { return nil }
        let voice = dir.appendingPathComponent("voices/de_DE-thorsten-medium.onnx").path
        return FileManager.default.fileExists(atPath: voice) ? voice : nil
    }

    /// Hat der Nutzer/Entwickler einen eigenen Interpreter gewaehlt (Env oder
    /// Einstellungen)? Dann gilt der bisherige Weg `python -m djqwen`, auch wenn
    /// ein gebuendelter Kern in der App liegt.
    static var hasCoreOverride: Bool {
        if let e = env["DJQWEN_REPO"], !e.isEmpty { return true }
        if let s = defaults.string(forKey: Key.repo), !s.isEmpty { return true }
        if let e = env["DJQWEN_PYTHON"], !e.isEmpty { return true }
        if let s = defaults.string(forKey: Key.python), !s.isEmpty { return true }
        return false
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
