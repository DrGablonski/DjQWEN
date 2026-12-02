import Foundation

/// Feste Konstanten fuer den Sidecar (Port via DJQWEN_PORT ueberschreibbar).
enum DQ {
    static var port: Int {
        Int(ProcessInfo.processInfo.environment["DJQWEN_PORT"] ?? "") ?? 8765
    }
    static let host = "127.0.0.1"
    static var base: URL { URL(string: "http://\(host):\(port)")! }
    static var eventsURL: URL { URL(string: "ws://\(host):\(port)/events")! }

    /// Python-Interpreter (venv); Env DJQWEN_PYTHON ueberschreibt ihn.
    static let python = ProcessInfo.processInfo.environment["DJQWEN_PYTHON"]
        ?? "/Users/gho/DjQwen/.venv/bin/python"
    static let repo = ProcessInfo.processInfo.environment["DJQWEN_REPO"]
        ?? "/Users/gho/DjQwen"
    static let logPath = "/tmp/djqwen-serve.log"

    /// UserDefaults-Schluessel des Einstellungs-Fensters.
    static let defaultsJellyfinURL = "djqwen.jellyfin.url"
    static let defaultsJellyfinKey = "djqwen.jellyfin.key"
    static let defaultsBaerEnabled = "djqwen.baer.enabled"
}

/// Antwort von GET /status bzw. {"type":"status",...} ueber /events.
/// Alle Feldermueter toleranter als noetig, damit neue Kernfelder nicht stoeren.
struct ServerStatus: Codable, Equatable {
    struct Track: Codable, Equatable {
        let key: String
        let title: String
        let url: String?
        let duration: Double?
        let uploader: String?
    }
    /// Queue-Eintrag = [key, requester]-Array aus dem Kern.
    struct QueueEntry: Codable, Equatable {
        let key: String
        let requester: String
        init(from decoder: Decoder) throws {
            var c = try decoder.unkeyedContainer()
            key = try c.decode(String.self)
            requester = c.isAtEnd ? "" : ((try? c.decode(String.self)) ?? "")
        }
    }

    let state: String            // "stopped" | "playing" | "paused"
    let track: Track?
    let requester: String?
    let position: Double         // Sekunden
    let duration: Double?
    let volume: Int              // 0-100
    let video: Bool?
    let queue: [QueueEntry]
    let audioOk: Bool?
    let jellyfin: Bool?
    let cacheBytes: Int?
    let baer: Bool?              // Baer-Buehne laeuft (Core)
    let bpm: Double?             // gemessenes Songtempo, 0 = unbekannt

    enum CodingKeys: String, CodingKey {
        case state, track, requester, position, duration, volume, video, queue, jellyfin
        case audioOk = "audio_ok"
        case cacheBytes = "cache_bytes"
        case baer, bpm
    }
}

/// mm:ss fuer Anzeige.
func mmss(_ t: Double) -> String {
    guard t.isFinite, t >= 0 else { return "0:00" }
    return String(format: "%d:%02d", Int(t) / 60, Int(t) % 60)
}
