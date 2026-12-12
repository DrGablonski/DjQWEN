import AppKit
import Foundation
import Observation

/// Startet und ueberwacht den Python-Kern.
///
/// Zwei Wege, je nach Installation (Vorrangreihenfolge in `AppConfig`):
/// - Gebuendelter Kern (eingebettete App): `Contents/Resources/core/djqwen-core
///   serve --port <p>` – PyInstaller-Onedir aus `macapp/package/build-core.sh`,
///   inklusive Python, Abhaengigkeiten, ffmpeg und Stimme. Ohne Installation.
/// - Entwickler-Fallback: `<python> -m djqwen serve --port <p>` mit Repo als
///   Arbeitsverzeichnis – wenn Env `DJQWEN_PYTHON`/`DJQWEN_REPO` oder die
///   Einstellung „Python-Kern“ einen eigenen Interpreter setzen, oder wenn in
///   der App kein gebuendelter Kern liegt.
///
/// - Pro Start ein frisches Zufalls-Token (Env `DJQWEN_TOKEN`).
/// - Secrets aus dem Schluesselbund als Env (`DJQWEN_JELLYFIN_API_KEY`, `DJQWEN_LLM_API_KEY`).
/// - Health-Check (`GET /healthz`) beim Hochfahren und danach alle 5 s;
///   3 Fehlschlaege in Folge = haengt -> beenden und neu starten.
/// - Crash-Neustart mit Backoff 1, 2, 4, 8, 16, 30 s; nach 60 s stabilem Lauf
///   zaehlt der Zaehler wieder von vorn. Nach `maxRestarts` Versuchen: Fehlerzustand
///   (bei fehlenden Modulen und belegtem Port sofort).
/// - Beim App-Ende wird der eigene Kindprozess beendet (SIGTERM, nach 2 s SIGKILL).
@Observable
@MainActor
final class SidecarManager {
    enum Status: Equatable {
        case idle
        case starting(attempt: Int)
        case running(external: Bool)
        case failed(String)
    }

    private(set) var status: Status = .idle
    private(set) var endpoint: CoreEndpoint?

    /// Kern ist bereit (neuer Endpunkt). Wird nach jedem (Neu-)Start gerufen.
    @ObservationIgnored var onReady: ((CoreEndpoint) -> Void)?
    /// Kern verloren (Crash, haengt, Neustart).
    @ObservationIgnored var onLost: (() -> Void)?

    @ObservationIgnored private var process: Process?
    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var crashCount = 0
    @ObservationIgnored private var runningSince: Date?
    @ObservationIgnored private var monitorTask: Task<Void, Never>?
    @ObservationIgnored private var restartTask: Task<Void, Never>?
    @ObservationIgnored private var quitting = false

    private let maxRestarts = 6
    private let backoff: [Double] = [1, 2, 4, 8, 16, 30]

    var isExternal: Bool { status == .running(external: true) }

    var statusText: String {
        switch status {
        case .idle: return "Kern nicht gestartet"
        case .starting(let attempt):
            return attempt == 0 ? "Kern startet …" : "Kern startet neu (Versuch \(attempt)) …"
        case .running(let external): return external ? "Verbunden (externer Kern)" : "Kern läuft"
        case .failed(let message): return message
        }
    }

    // MARK: - Start

    func start() {
        guard !quitting else { return }
        switch status {
        case .running, .starting: return
        default: break
        }
        crashCount = 0
        status = .starting(attempt: 0)
        Task { await bootstrap() }
    }

    private func bootstrap() async {
        let port = AppConfig.port
        await killStaleChild(port: port)

        // Entwicklung: extern gestarteter Kern mit bekanntem Token -> anhaengen.
        if let token = AppConfig.externalToken {
            let ep = CoreEndpoint(port: port, token: token)
            if await APIClient(endpoint: ep).healthz() {
                endpoint = ep
                status = .running(external: true)
                startMonitor(generation: generation, endpoint: ep, ownProcess: false)
                onReady?(ep)
                return
            }
        }
        let probe = CoreEndpoint(port: port, token: "")
        if await APIClient(endpoint: probe).healthz() {
            status = .failed("Auf Port \(port) läuft bereits ein anderer DjQwen-Kern. "
                + "Beende ihn oder wähle in den Einstellungen einen anderen Port.")
            return
        }
        spawn()
    }

    /// Kindprozess eines frueheren (abgestuerzten) App-Laufs beenden, falls er
    /// noch lebt UND der Port antwortet – dann ist es sehr wahrscheinlich unserer.
    private func killStaleChild(port: Int) async {
        let pid = Int32(UserDefaults.standard.integer(forKey: AppConfig.Key.childPID))
        guard pid > 1, kill(pid, 0) == 0 else { return }
        let probe = CoreEndpoint(port: port, token: "")
        guard await APIClient(endpoint: probe).healthz() else { return }
        kill(pid, SIGTERM)
        for _ in 0..<20 {
            try? await Task.sleep(for: .milliseconds(150))
            if kill(pid, 0) != 0 { break }
        }
        if kill(pid, 0) == 0 { kill(pid, SIGKILL) }
        UserDefaults.standard.removeObject(forKey: AppConfig.Key.childPID)
        try? await Task.sleep(for: .milliseconds(300))
    }

    // MARK: - Prozess

    private static func makeToken() -> String {
        var rng = SystemRandomNumberGenerator()
        return (0..<32).map { _ in String(format: "%02x", UInt8.random(in: 0...255, using: &rng)) }.joined()
    }

    private func environment(port: Int, token: String) -> [String: String] {
        var env = ProcessInfo.processInfo.environment
        env["DJQWEN_TOKEN"] = token
        env["DJQWEN_PORT"] = String(port)
        env["PYTHONUNBUFFERED"] = "1"
        env["DJQWEN_LOG_DIR"] = AppConfig.logDirectory.path
        env["PATH"] = AppConfig.extendedPATH(env["PATH"])
        if !AppConfig.hasCoreOverride, let core = AppConfig.bundledCoreDirectory {
            env["PATH"] = core.path + ":" + (env["PATH"] ?? "")
        }
        if !AppConfig.piperBin.isEmpty { env["DJQWEN_PIPER_BIN"] = AppConfig.piperBin }
        // Stimme: Nutzerauswahl vor der gebuendelten Standard-Stimme; ohne beides
        // gilt der Kern-Default (leer = DJ bleibt stumm, siehe AGENTS.md).
        if !AppConfig.piperVoice.isEmpty {
            env["DJQWEN_PIPER_VOICE"] = AppConfig.piperVoice
        } else if !AppConfig.hasCoreOverride, let bundled = AppConfig.bundledVoicePath {
            env["DJQWEN_PIPER_VOICE"] = bundled
        }
        let defaults = UserDefaults.standard
        if let folder = defaults.string(forKey: "music.folder") {
            env["DJQWEN_MUSIC_FOLDER"] = folder
        }
        // Beim Entfernen eines Profils keine Schluessel aus TOML oder der Umgebung erben.
        if defaults.object(forKey: AppConfig.Key.jellyfinURL) != nil {
            env["DJQWEN_APP_JELLYFIN"] = "1"
            env["DJQWEN_JELLYFIN_URL"] = nil
            env["DJQWEN_JELLYFIN_API_KEY"] = nil
        }
        if defaults.object(forKey: AppConfig.Key.llmProfiles) != nil {
            env["DJQWEN_APP_LLM"] = "1"
            env["DJQWEN_LLM_BASE_URL"] = nil
            env["DJQWEN_LLM_MODEL"] = nil
            env["DJQWEN_LLM_API_KEY"] = nil
        }
        // Nicht-geheime Verbindungsdaten (App ist hier die Quelle der Wahrheit).
        let jfURL = AppConfig.jellyfinURL.trimmingCharacters(in: .whitespacesAndNewlines)
        if !jfURL.isEmpty { env["DJQWEN_JELLYFIN_URL"] = jfURL }
        if let profile = AppConfig.activeLLMProfile {
            if !profile.baseURL.isEmpty { env["DJQWEN_LLM_BASE_URL"] = profile.baseURL }
            if !profile.model.isEmpty { env["DJQWEN_LLM_MODEL"] = profile.model }
            if let key = Keychain.get(profile.keychainAccount) { env["DJQWEN_LLM_API_KEY"] = key }
        }
        // Secrets aus dem Schluesselbund.
        if let key = Keychain.get(Keychain.Account.jellyfinKey) { env["DJQWEN_JELLYFIN_API_KEY"] = key }
        return env
    }

    private func openLogHandle() -> FileHandle? {
        let fm = FileManager.default
        let url = AppConfig.logFile
        try? fm.createDirectory(at: AppConfig.logDirectory, withIntermediateDirectories: true)
        // Rotation light: > 10 MB -> nach core.log.1 verschieben.
        if let size = (try? fm.attributesOfItem(atPath: url.path))?[.size] as? NSNumber,
           size.intValue > 10 * 1024 * 1024 {
            let old = url.appendingPathExtension("1")
            try? fm.removeItem(at: old)
            try? fm.moveItem(at: url, to: old)
        }
        if !fm.fileExists(atPath: url.path) {
            fm.createFile(atPath: url.path, contents: nil)
        }
        guard let handle = try? FileHandle(forWritingTo: url) else { return nil }
        _ = try? handle.seekToEnd()
        let banner = "\n==== DjQwen-Kern-Start \(Date()) ====\n"
        try? handle.write(contentsOf: Data(banner.utf8))
        return handle
    }

    private func spawn() {
        guard !quitting else { return }
        generation += 1
        let gen = generation
        let port = AppConfig.port
        let token = Self.makeToken()
        let executable = AppConfig.pythonPath
        let repo = AppConfig.pythonRepo
        let bundled = !AppConfig.hasCoreOverride && AppConfig.bundledCoreExecutable != nil

        guard FileManager.default.isExecutableFile(atPath: executable) else {
            status = .failed("Kern fehlt. Bitte die vollständige App installieren oder in „Kern & Pfade“ "
                             + "einen Python-Interpreter mit DjQwen wählen. Gesucht: " + executable)
            return
        }

        let p = Process()
        p.executableURL = URL(fileURLWithPath: executable)
        p.arguments = bundled ? ["serve", "--port", String(port)]
                              : ["-m", "djqwen", "serve", "--port", String(port)]
        var isDir: ObjCBool = false
        if !bundled, FileManager.default.fileExists(atPath: repo, isDirectory: &isDir), isDir.boolValue {
            p.currentDirectoryURL = URL(fileURLWithPath: repo)
        }
        p.environment = environment(port: port, token: token)
        if let log = openLogHandle() {
            p.standardOutput = log
            p.standardError = log
        }
        p.standardInput = FileHandle.nullDevice
        p.terminationHandler = { [weak self] proc in
            let code = proc.terminationStatus
            Task { @MainActor in self?.processExited(generation: gen, code: code) }
        }
        do {
            try p.run()
        } catch {
            status = .failed("Kern nicht startbar (\(executable)): \(error.localizedDescription)")
            return
        }
        process = p
        UserDefaults.standard.set(Int(p.processIdentifier), forKey: AppConfig.Key.childPID)
        let ep = CoreEndpoint(port: port, token: token)
        endpoint = ep
        monitorTask?.cancel()
        monitorTask = Task { [weak self] in
            await self?.waitUntilHealthy(generation: gen, endpoint: ep)
        }
    }

    private func waitUntilHealthy(generation gen: Int, endpoint ep: CoreEndpoint) async {
        let api = APIClient(endpoint: ep)
        let deadline = Date().addingTimeInterval(60)   // Erststart (Imports, Modelle) kann dauern
        while !Task.isCancelled, gen == generation {
            if await api.healthz() {
                guard gen == generation, !quitting else { return }
                status = .running(external: false)
                runningSince = Date()
                onReady?(ep)
                startMonitor(generation: gen, endpoint: ep, ownProcess: true)
                return
            }
            if Date() > deadline {
                status = .failed("Der Kern antwortet nach 60 Sekunden noch nicht. Bitte Port und Log prüfen.")
                process?.terminate()        // terminationHandler ignoriert: Status bleibt failed
                generation += 1
                return
            }
            try? await Task.sleep(for: .milliseconds(400))
        }
    }

    private func startMonitor(generation gen: Int, endpoint ep: CoreEndpoint, ownProcess: Bool) {
        monitorTask?.cancel()
        monitorTask = Task { [weak self] in
            let api = APIClient(endpoint: ep)
            var failures = 0
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(5))
                guard let self, gen == self.generation, !Task.isCancelled else { return }
                if await api.healthz() {
                    failures = 0
                    if let since = self.runningSince, Date().timeIntervalSince(since) > 60 {
                        self.crashCount = 0
                    }
                    continue
                }
                failures += 1
                guard failures >= 3 else { continue }
                if ownProcess {
                    // Haengt: beenden -> terminationHandler startet mit Backoff neu.
                    self.process?.terminate()
                } else {
                    self.onLost?()
                    self.endpoint = nil
                    self.status = .failed("Externer Kern antwortet nicht mehr.")
                }
                return
            }
        }
    }

    /// Nur bekannte Ursachen anzeigen. Keine ungefilterten Logzeilen in die Oberfläche kopieren.
    private static func startupHint() -> String? {
        guard let file = try? FileHandle(forReadingFrom: AppConfig.logFile) else { return nil }
        defer { try? file.close() }
        guard let end = try? file.seekToEnd() else { return nil }
        try? file.seek(toOffset: end > 8192 ? end - 8192 : 0)
        guard let data = try? file.readToEnd() else { return nil }
        let text = String(decoding: data, as: UTF8.self)
            .components(separatedBy: "==== DjQwen-Kern-Start").last ?? ""
        if text.contains("No module named") || text.contains("ModuleNotFoundError") {
            return "Python-Paket fehlt. Bitte die vollständige App installieren oder die Projektumgebung mit uv pip install -e . einrichten."
        }
        if text.lowercased().contains("address already in use") {
            return "Der Port ist belegt. Bitte unter „Kern & Pfade“ einen freien Port wählen."
        }
        return nil
    }

    private func processExited(generation gen: Int, code: Int32) {
        guard gen == generation, !quitting else { return }
        process = nil
        monitorTask?.cancel()
        endpoint = nil
        UserDefaults.standard.removeObject(forKey: AppConfig.Key.childPID)
        onLost?()
        let early = runningSince == nil
        if let since = runningSince, Date().timeIntervalSince(since) > 60 { crashCount = 0 }
        runningSince = nil
        crashCount += 1
        if early, let hint = Self.startupHint() {
            status = .failed(hint)
            return
        }
        guard crashCount <= (early ? 1 : maxRestarts) else {
            status = .failed("Kern beendet (Code \(code)). Bitte Kernpfad, Port und Log prüfen.")
            return
        }
        status = .starting(attempt: crashCount)
        let delay = backoff[min(crashCount - 1, backoff.count - 1)]
        restartTask?.cancel()
        restartTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(delay))
            guard let self, !Task.isCancelled, !self.quitting, self.process == nil else { return }
            self.spawn()
        }
    }

    // MARK: - Neustart / Ende

    /// Manueller Neustart (z. B. nach Aenderung von Schluesseln/Pfaden).
    /// Bei einem externen Kern wird nur neu verbunden.
    func restart() {
        guard !quitting else { return }
        generation += 1                 // alte Handler/Monitore entwerten
        monitorTask?.cancel()
        restartTask?.cancel()
        crashCount = 0
        runningSince = nil
        endpoint = nil
        onLost?()
        status = .starting(attempt: 0)
        let dying = process
        process = nil
        Task { [weak self] in
            if let dying {
                await Self.terminate(dying, grace: 3)
            }
            try? await Task.sleep(for: .milliseconds(300))   // Port freigeben lassen
            guard let self else { return }
            UserDefaults.standard.removeObject(forKey: AppConfig.Key.childPID)
            await self.bootstrap()
        }
    }

    /// Fehlerzustand verlassen und erneut versuchen.
    func retry() {
        if case .failed = status {
            status = .idle
            start()
        } else {
            restart()
        }
    }

    /// SIGTERM, nach `grace` Sekunden SIGKILL – wartet ausserhalb des MainActors.
    nonisolated private static func terminate(_ p: Process, grace: Double) async {
        await Task.detached {
            guard p.isRunning else { return }
            p.terminate()
            let deadline = Date().addingTimeInterval(grace)
            while p.isRunning && Date() < deadline { usleep(50_000) }
            if p.isRunning { kill(p.processIdentifier, SIGKILL) }
        }.value
    }

    /// Synchron beim App-Ende (applicationWillTerminate).
    func shutdownNow() {
        quitting = true
        generation += 1
        monitorTask?.cancel()
        restartTask?.cancel()
        guard let p = process else { return }
        process = nil
        if p.isRunning {
            p.terminate()
            let deadline = Date().addingTimeInterval(2)
            while p.isRunning && Date() < deadline { usleep(50_000) }
            if p.isRunning { kill(p.processIdentifier, SIGKILL) }
        }
        UserDefaults.standard.removeObject(forKey: AppConfig.Key.childPID)
    }

    /// Log im Finder/Konsole oeffnen.
    func openLog() {
        let url = AppConfig.logFile
        if FileManager.default.fileExists(atPath: url.path) {
            NSWorkspace.shared.open(url)
        } else {
            NSWorkspace.shared.open(AppConfig.logDirectory)
        }
    }
}
