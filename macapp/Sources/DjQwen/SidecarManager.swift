import AppKit
import Combine

/// Startet/ueberwacht den Python-Sidecar (`python -m djqwen serve`).
/// Antwortet bereits http://127.0.0.1:8765/healthz, wird nur verbunden.
/// Alle Publikationen und Prozess-Zugriffe laufen auf dem Main-Queue.
final class SidecarManager: ObservableObject {
    enum ConnState: Equatable {
        case connecting
        case ready
        case error(String)
    }

    @Published private(set) var state: ConnState = .connecting
    /// true, wenn der Kern von uns gestartet wurde (Attach-Modus = false).
    @Published private(set) var startedOwnProcess = false

    private var process: Process?
    private var quitRequested = false
    private var attempts = 0                 // Crash-Neustarts (Backoff 1,2,4,8 s)
    private let maxAttempts = 5
    private var healthGeneration = 0         // verwirft alte Health-Polls nach Kill/Restart

    private let onReady: () -> Void

    init(onReady: @escaping () -> Void) {
        self.onReady = onReady
        // Beim Beenden der App den eigenen Kind-Prozess mitnehmen.
        // queue: nil -> laeuft synchron auf dem postenden (Main-)Thread vor dem Exit.
        NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { [weak self] _ in
            self?.shutdownNow()
        }
    }

    // ------------------------------------------------------------------ Start
    /// Baer-Bildpaket im App-Bundle (Contents/Resources/baer_assets), sonst nil.
    static var baerAssetsPath: String? {
        guard let res = Bundle.main.resourceURL else { return nil }
        let path = res.appendingPathComponent("baer_assets").path
        var isDir: ObjCBool = false
        return FileManager.default.fileExists(atPath: path, isDirectory: &isDir) && isDir.boolValue
            ? path : nil
    }

    func start() {
        precondition(Thread.isMainThread)
        healthz(timeout: 1) { [weak self] ok in
            DispatchQueue.main.async {
                guard let self, !self.quitRequested else { return }
                if ok {
                    self.startedOwnProcess = false
                    self.markReady()
                } else {
                    self.spawn()
                }
            }
        }
    }

    // ------------------------------------------------------------------ Spawn
    private func spawn() {
        precondition(Thread.isMainThread)
        state = .connecting
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/bin/sh")
        p.arguments = ["-c", "exec '\(DQ.python)' -m djqwen serve"]
        p.currentDirectoryURL = URL(fileURLWithPath: DQ.repo)
        var env = ProcessInfo.processInfo.environment
        env["DJQWEN_PORT"] = String(DQ.port)
        // Einstellungen aus dem Einstellungs-Fenster (nur was der Nutzer gesetzt hat).
        let defaults = UserDefaults.standard
        if let s = defaults.string(forKey: DQ.defaultsJellyfinURL), !s.isEmpty {
            env["JELLYFIN_URL"] = s
        }
        if let s = defaults.string(forKey: DQ.defaultsJellyfinKey), !s.isEmpty {
            env["JELLYFIN_API_KEY"] = s
        }
        if defaults.object(forKey: DQ.defaultsBaerEnabled) != nil {
            env["BAER_ENABLED"] = defaults.bool(forKey: DQ.defaultsBaerEnabled) ? "1" : "0"
        }
        if let assets = Self.baerAssetsPath { env["BAER_ASSETS"] = assets }
        p.environment = env
        if FileManager.default.createFile(atPath: DQ.logPath, contents: nil),
           let log = FileHandle(forWritingAtPath: DQ.logPath) {
            log.seekToEndOfFile()
            p.standardOutput = log
            p.standardError = log
        }
        p.terminationHandler = { [weak self] proc in
            DispatchQueue.main.async { self?.processDied(proc) }
        }
        do {
            try p.run()
            process = p
            startedOwnProcess = true
            watchHealthUntilReady(deadline: Date().addingTimeInterval(30))
        } catch {
            state = .error("Sidecar nichtstartbar: \(error.localizedDescription)")
        }
    }

    private func processDied(_ p: Process) {
        guard !quitRequested, p === process else { return }
        process = nil
        healthGeneration += 1
        guard startedOwnProcess else { return }
        guard attempts < maxAttempts else {
            state = .error("Python-Kern abgestuerzt – Neustartversuche erschöpft (\(maxAttempts)).")
            return
        }
        attempts += 1
        state = .connecting
        let delays = [1.0, 2.0, 4.0, 8.0]
        let delay = delays[min(attempts - 1, delays.count - 1)]
        DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
            guard let self, !self.quitRequested, self.process == nil else { return }
            self.spawn()
        }
    }

    // ------------------------------------------------------------------ Health
    private func watchHealthUntilReady(deadline: Date) {
        let generation = healthGeneration
        func poll() {
            healthz(timeout: 1) { [weak self] ok in
                DispatchQueue.main.async {
                    guard let self, !self.quitRequested,
                          self.healthGeneration == generation else { return }
                    if ok {
                        self.attempts = 0
                        self.markReady()
                    } else if Date() < deadline {
                        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5, execute: poll)
                    } else {
                        self.killChild()
                        self.state = .error("Python-Kern wurde nicht bereit (Timeout 30 s); Log: \(DQ.logPath)")
                    }
                }
            }
        }
        poll()
    }

    /// healthz mit kurzem Timeout pruefen (Callback auf beliebigem Queue).
    private func healthz(timeout: TimeInterval, completion: @escaping (Bool) -> Void) {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = timeout
        cfg.timeoutIntervalForResource = timeout
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        var req = URLRequest(url: DQ.base.appendingPathComponent("healthz"))
        req.timeoutInterval = timeout
        URLSession(configuration: cfg).dataTask(with: req) { _, resp, _ in
            completion((resp as? HTTPURLResponse)?.statusCode == 200)
        }.resume()
    }

    private func markReady() {
        state = .ready
        onReady()
    }

    // ------------------------------------------------------------------ Stop
    /// Kern-Neustart nach Einstellungs-Aenderung: killen wie beim Beenden, dann
    /// frisch starten. Rueckwaertskompatibel zum Backoff: Der Zaehler wird
    /// zurueckgesetzt, ein manueller Neustart verbraucht keine Crash-Versuche.
    /// Im Attach-Modus (fremder Kern) tut sich nichts – die App soll fremde
    /// Server nicht abschiessen; das Einstellungs-Fenster weist darauf hin.
    func restartSidecar() {
        precondition(Thread.isMainThread)
        guard startedOwnProcess, !quitRequested else { return }
        healthGeneration += 1          // laufende Health-Polls entwerten
        attempts = 0
        let dying = process
        process = nil
        guard let dying, dying.isRunning else { spawn(); return }
        dying.terminate()
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let deadline = Date().addingTimeInterval(3)
            while dying.isRunning && Date() < deadline { usleep(50_000) }
            if dying.isRunning { kill(dying.processIdentifier, SIGKILL) }
            // Port freigeben lassen, sonst sieht der neue Kern den alten healthz.
            var waited = 0.0
            while waited < 6 {
                let sema = DispatchSemaphore(value: 0)
                var alive = true
                self.healthz(timeout: 0.5) { alive = $0; sema.signal() }
                sema.wait()
                if !alive { break }
                usleep(300_000)
                waited += 0.8
            }
            DispatchQueue.main.async {
                guard !self.quitRequested, self.process == nil else { return }
                self.spawn()
            }
        }
    }

    /// Nur den selbst erzeugten Kind-Prozess toeten (fremde Server bleiben heil).
    private func killChild() {
        guard let p = process else { return }
        process = nil
        if p.isRunning { p.terminate() }
    }

    /// Von willTerminate: synchron schliessen, damit pgrep direkt danach leer ist.
    private func shutdownNow() {
        quitRequested = true
        healthGeneration += 1
        guard startedOwnProcess, let p = process else { return }
        process = nil
        if p.isRunning { p.terminate() }
        let deadline = Date().addingTimeInterval(2)
        while p.isRunning && Date() < deadline { usleep(50_000) }
        if p.isRunning { kill(p.processIdentifier, SIGKILL) }
    }
}
