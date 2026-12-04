import Foundation
#if canImport(FoundationNetworking)
// Nur unter Linux (CI: ci/swift-e2e kompiliert diese Datei mit) – dort liegt URLSession hier.
import FoundationNetworking
#endif

/// Ein dekodiertes Kern-Ereignis (`Event.to_json()` = {type, data, ts}).
enum CoreEvent: Sendable {
    case state(PlayerSnapshot)
    case position(PositionPayload)
    case track(TrackPayload)
    case queue(QueueState)
    case beat(BeatPayload)
    case dj(DJStatus)
    case djMessage(ChatPayload)
    case download(DownloadPayload)
    case health(Health)
    case error(ErrorPayload)
    case unknown(String)

    private struct Header: Decodable { let type: String }
    private struct Envelope<T: Decodable>: Decodable { let data: T }

    static func decode(_ data: Data) throws -> CoreEvent {
        let dec = JSONDecoder()
        let type = try dec.decode(Header.self, from: data).type
        func payload<T: Decodable>(_ t: T.Type) throws -> T {
            try dec.decode(Envelope<T>.self, from: data).data
        }
        switch type {
        case "state": return .state(try payload(PlayerSnapshot.self))
        case "position": return .position(try payload(PositionPayload.self))
        case "track": return .track(try payload(TrackPayload.self))
        case "queue": return .queue(try payload(QueueState.self))
        case "beat": return .beat(try payload(BeatPayload.self))
        case "dj": return .dj(try payload(DJStatus.self))
        case "dj_message": return .djMessage(try payload(ChatPayload.self))
        case "download": return .download(try payload(DownloadPayload.self))
        case "health": return .health(try payload(Health.self))
        case "error": return .error(try payload(ErrorPayload.self))
        default: return .unknown(type)
        }
    }
}

/// WebSocket auf `/api/v1/events?token=…` mit Auto-Reconnect (Backoff 0,5 → 10 s).
/// Laeuft auf dem MainActor; Empfangen ist async und blockiert die UI nicht.
@MainActor
final class EventStream {
    private let url: URL
    private let onEvent: (CoreEvent) -> Void
    private let onConnectionChange: (Bool) -> Void
    private var loop: Task<Void, Never>?
    private var socket: URLSessionWebSocketTask?
    private let session: URLSession

    init(url: URL,
         onEvent: @escaping (CoreEvent) -> Void,
         onConnectionChange: @escaping (Bool) -> Void) {
        self.url = url
        self.onEvent = onEvent
        self.onConnectionChange = onConnectionChange
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 60 * 60 * 24   // Ereignisstrom darf lange still sein
        self.session = URLSession(configuration: cfg)
    }

    func start() {
        guard loop == nil else { return }
        loop = Task { [weak self] in
            var delay: Double = 0.5
            while !Task.isCancelled {
                guard let self else { return }
                let receivedAny = await self.runOnce()
                self.onConnectionChange(false)
                if Task.isCancelled { return }
                if receivedAny { delay = 0.5 }
                try? await Task.sleep(for: .seconds(delay))
                delay = min(delay * 2, 10)
            }
        }
    }

    func stop() {
        loop?.cancel()
        loop = nil
        socket?.cancel(with: .goingAway, reason: nil)
        socket = nil
    }

    /// Eine Verbindung bis zum Abbruch bedienen. true, wenn mind. eine Nachricht kam.
    private func runOnce() async -> Bool {
        let ws = session.webSocketTask(with: url)
        ws.maximumMessageSize = 8 * 1024 * 1024
        socket = ws
        ws.resume()
        var receivedAny = false
        let pinger = Task { [weak ws] in
            // Tote Verbindungen erkennen (z. B. Kern per SIGKILL weg).
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(15))
                guard let ws, !Task.isCancelled else { return }
                ws.sendPing { error in
                    if error != nil { ws.cancel(with: .abnormalClosure, reason: nil) }
                }
            }
        }
        defer { pinger.cancel() }
        do {
            while !Task.isCancelled {
                let message = try await ws.receive()
                if !receivedAny {
                    receivedAny = true
                    onConnectionChange(true)
                }
                let data: Data?
                switch message {
                case .string(let text): data = text.data(using: .utf8)
                case .data(let d): data = d
                @unknown default: data = nil
                }
                guard let data else { continue }
                do {
                    onEvent(try CoreEvent.decode(data))
                } catch {
                    NSLog("DjQwen: Ereignis nicht lesbar: \(error)")
                }
            }
        } catch {
            // Verbindung weg – Aufrufer verbindet neu.
        }
        ws.cancel(with: .goingAway, reason: nil)
        if socket === ws { socket = nil }
        return receivedAny
    }
}
