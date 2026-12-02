import AppKit
import Combine

/// WebSocket-Client auf /events; bei Abbruch 2-s-Polling GET /status als
/// Fallback, danach erneut WS. Position wird zwischen Pushes lokal fortgeschrieben.
@MainActor
final class StatusClient: ObservableObject {
    @Published private(set) var status: ServerStatus?
    @Published private(set) var wsConnected = false
    /// Fluessige Anzeigeposition (Sekunden), 250-ms-Timer zwischen Status-Pushes.
    @Published var displayPosition: Double = 0
    /// Lautstaerke-Slider (0-100); wird nur ausserhalb des Schiebens ueberschrieben.
    @Published var volume: Double = 70
    /// true, waehrend der Nutzer den Fortschrittsbalken zieht (kein Vorschreiben).
    @Published var scrubbing = false
    @Published var volumeEditing = false

    private var loop: Task<Void, Never>?
    private var timer: Timer?
    private var started = false

    var isPlaying: Bool { status?.state == "playing" }
    var duration: Double? { status?.duration }
    var trackTitle: String? { status?.track?.title }
    /// Baer-Buehne zeigen? Nur bei laufender Wiedergabe und wenn der Kern den
    /// tanzenden Baer als aktuelle Bildquelle meldet.
    var showBaerStage: Bool { isPlaying && status?.baer == true }
    /// Gemessenes Songtempo (0 = unbekannt).
    var bpm: Int { Int(status?.bpm ?? 0) }

    func start() {
        guard !started else { return }
        started = true
        timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.advancePosition() }
        }
        loop = Task { [weak self] in
            while !Task.isCancelled {
                guard let self else { return }
                await self.runWebSocket()
                self.wsConnected = false
                await self.pollFallback()
            }
        }
    }

    // ------------------------------------------------------------- WebSocket
    /// Blockiert, bis die Verbindung sich loest oder der Task abbricht.
    private func runWebSocket() async {
        let cfg = URLSessionConfiguration.default
        let session = URLSession(configuration: cfg)
        let ws = session.webSocketTask(with: DQ.eventsURL)
        ws.resume()
        do {
            while !Task.isCancelled {
                let message = try await receive(ws)
                if case let .string(text) = message { apply(text) }
            }
        } catch {
            ws.cancel()
        }
        session.invalidateAndCancel()
    }

    private func receive(_ ws: URLSessionWebSocketTask) async throws -> URLSessionWebSocketTask.Message {
        try await withCheckedThrowingContinuation { cont in
            ws.receive { result in
                switch result {
                case .success(let message): cont.resume(returning: message)
                case .failure(let error): cont.resume(throwing: error)
                }
            }
        }
    }

    private func apply(_ text: String) {
        guard let data = text.data(using: .utf8),
              let envelope = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              envelope["type"] as? String == "status",
              let s = try? JSONDecoder().decode(ServerStatus.self, from: data)
        else { return }
        wsConnected = true
        status = s
        if !scrubbing { displayPosition = s.position }
        if !volumeEditing { volume = Double(s.volume) }
    }

    // ------------------------------------------------------------- Fallback
    /// Einmal GET /status, dann 2 s warten; der aufgerufene Loop versucht danach WS erneut.
    private func pollFallback() async {
        var req = URLRequest(url: DQ.base.appendingPathComponent("status"), timeoutInterval: 2)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        if let (data, resp) = try? await URLSession.shared.data(for: req),
           (resp as? HTTPURLResponse)?.statusCode == 200,
           let s = try? JSONDecoder().decode(ServerStatus.self, from: data) {
            status = s
            if !scrubbing { displayPosition = s.position }
            if !volumeEditing { volume = Double(s.volume) }
        }
        try? await Task.sleep(nanoseconds: 2_000_000_000)
    }

    private func advancePosition() {
        guard !scrubbing, let s = status, s.state == "playing" else { return }
        if let d = s.duration, d > 0 {
            displayPosition = min(displayPosition + 0.25, d)
        } else {
            displayPosition += 0.25
        }
    }

    // ------------------------------------------------------------- Kommandos
    private func cmd(_ payload: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: payload) else { return }
        var req = URLRequest(url: DQ.base.appendingPathComponent("cmd"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = data
        URLSession.shared.dataTask(with: req).resume()
    }

    func toggle() { cmd(["action": "toggle"]) }
    func skip() { cmd(["action": "skip"]) }
    func stop() { cmd(["action": "stop"]) }
    func clearQueue() { cmd(["action": "queue_clear"]) }
    func commitVolume() { cmd(["action": "volume", "value": Int(volume.rounded())]) }
    func seek(_ seconds: Double) {
        cmd(["action": "seek", "seconds": seconds])
        displayPosition = seconds
    }
}
