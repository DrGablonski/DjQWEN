import Foundation

// Codable-Modelle nach djqwen/model.py (`to_json`) und den Kern-Antworten (ci/swift-e2e prueft das Dekodieren).
// Alle Decoder sind TOLERANT: unbekannte Felder werden ignoriert, fehlende
// bekommen Defaults – der Kern wird parallel gebaut und darf Felder ergaenzen.

extension KeyedDecodingContainer where Key == AnyKey {
    func string(_ keys: String..., default def: String = "") -> String {
        for k in keys { if let v = first(String.self, k) { return v } }
        return def
    }
    func double(_ keys: String...) -> Double? {
        for k in keys { if let v = first(Double.self, k) { return v } }
        return nil
    }
    func int(_ keys: String...) -> Int? {
        for k in keys {
            if let v = first(Int.self, k) { return v }
            if let d = first(Double.self, k), d.isFinite { return Int(d) }
        }
        return nil
    }
    func bool(_ keys: String...) -> Bool? {
        for k in keys {
            if let v = first(Bool.self, k) { return v }
            if let j = first(JSONValue.self, k), let b = j.boolValue { return b }
        }
        return nil
    }
}

// MARK: - Track / Queue

enum SourceKind: String, Sendable {
    case jellyfin, youtube, file, unknown

    var label: String {
        switch self {
        case .jellyfin: return "Jellyfin"
        case .youtube: return "YouTube"
        case .file: return "Datei"
        case .unknown: return "?"
        }
    }
}

/// `Track.to_json()`: ref ("<source>:<id>"), title, artist, album, duration,
/// artwork_url, year, genres, loudness_lufs, extra, source.
struct Track: Decodable, Hashable, Identifiable, Sendable {
    var ref: String
    var title: String
    var artist: String
    var album: String
    var duration: Double
    var artworkURL: String
    var year: Int?
    var genres: [String]
    var loudnessLUFS: Double?
    var source: SourceKind
    var extra: [String: JSONValue]

    var id: String { ref }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        ref = c.string("ref")
        title = c.string("title", "name")
        artist = c.string("artist")
        album = c.string("album")
        duration = c.double("duration") ?? 0
        artworkURL = c.string("artwork_url")
        year = c.int("year")
        genres = c.first([String].self, "genres") ?? []
        loudnessLUFS = c.double("loudness_lufs")
        let src = c.string("source", default: String(ref.split(separator: ":").first ?? ""))
        source = SourceKind(rawValue: src) ?? .unknown
        extra = c.first([String: JSONValue].self, "extra") ?? [:]
        if title.isEmpty { title = ref.isEmpty ? "Unbekannter Titel" : ref }
    }

    /// "Titel – Interpret" fuer kompakte Anzeigen.
    var displayLine: String { artist.isEmpty ? title : "\(title) – \(artist)" }
}

/// `QueueItem.to_json()`: id, origin ("user" | "dj" | "playlist:<name>"), added_at, track.
struct QueueItem: Decodable, Hashable, Identifiable, Sendable {
    var id: String
    var origin: String
    var addedAt: Double
    var track: Track

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        guard let t = c.first(Track.self, "track") else {
            throw DecodingError.keyNotFound(AnyKey("track"),
                .init(codingPath: decoder.codingPath, debugDescription: "QueueItem ohne track"))
        }
        track = t
        id = c.string("id", default: t.ref)
        origin = c.string("origin", default: "user")
        addedAt = c.double("added_at") ?? 0
    }

    var originLabel: String? {
        if origin == "dj" { return "DJ" }
        if origin.hasPrefix("playlist:") { return String(origin.dropFirst("playlist:".count)) }
        return nil
    }
}

/// `queue`-Objekt: {items: [QueueItem], history_len}.
struct QueueState: Decodable, Sendable, Equatable {
    var items: [QueueItem]
    var historyLen: Int

    init(items: [QueueItem] = [], historyLen: Int = 0) {
        self.items = items
        self.historyLen = historyLen
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        items = c.first(LossyArray<QueueItem>.self, "items")?.values ?? []
        historyLen = c.int("history_len") ?? 0
    }
}

/// Array, das kaputte Elemente ueberspringt statt komplett zu scheitern.
struct LossyArray<Element: Decodable>: Decodable {
    var values: [Element]

    init(from decoder: Decoder) throws {
        var c = try decoder.unkeyedContainer()
        var out: [Element] = []
        while !c.isAtEnd {
            if let v = try? c.decode(Element.self) {
                out.append(v)
            } else if (try? c.decode(JSONValue.self)) == nil {
                break                                // kann nicht weiterlesen -> abbrechen
            }
        }
        values = out
    }
}

// MARK: - Zustand

enum PlayState: String, Sendable {
    case stopped, loading, playing, paused
}

enum RepeatMode: String, Sendable, CaseIterable {
    case off, one, all

    var next: RepeatMode {
        switch self {
        case .off: return .all
        case .all: return .one
        case .one: return .off
        }
    }
}

/// Ein Health-Eintrag: der Kern darf bool, String ("ok", "error: …", "disabled")
/// oder ein Objekt {ok, detail} schicken.
struct HealthStatus: Decodable, Sendable, Equatable {
    /// nil = unbekannt/deaktiviert
    var ok: Bool?
    var detail: String

    init(ok: Bool?, detail: String = "") {
        self.ok = ok
        self.detail = detail
    }

    init(from decoder: Decoder) throws {
        let v = try JSONValue(from: decoder)
        switch v {
        case .bool(let b):
            self.init(ok: b)
        case .string(let s):
            let low = s.lowercased()
            if ["ok", "true", "up", "ready", "online"].contains(low) {
                self.init(ok: true, detail: s)
            } else if ["disabled", "off", "none", "unknown", ""].contains(low) {
                self.init(ok: nil, detail: s)
            } else {
                self.init(ok: false, detail: s)
            }
        case .object(let o):
            self.init(ok: o["ok"]?.boolValue,
                      detail: o["detail"]?.stringValue ?? o["message"]?.stringValue ?? "")
        case .number(let n):
            self.init(ok: n != 0)
        default:
            self.init(ok: nil)
        }
    }
}

/// `health`: {audio, jellyfin, llm, tts}
struct Health: Decodable, Sendable, Equatable {
    var audio = HealthStatus(ok: nil)
    var jellyfin = HealthStatus(ok: nil)
    var llm = HealthStatus(ok: nil)
    var youtube = HealthStatus(ok: nil)
    var tts = HealthStatus(ok: nil)

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        audio = c.first(HealthStatus.self, "audio") ?? HealthStatus(ok: nil)
        jellyfin = c.first(HealthStatus.self, "jellyfin") ?? HealthStatus(ok: nil)
        llm = c.first(HealthStatus.self, "llm") ?? HealthStatus(ok: nil)
        youtube = c.first(HealthStatus.self, "youtube") ?? HealthStatus(ok: nil)
        tts = c.first(HealthStatus.self, "tts") ?? HealthStatus(ok: nil)
    }

    var entries: [HealthEntry] {
        [HealthEntry(name: "Audio", status: audio),
         HealthEntry(name: "Jellyfin", status: jellyfin),
         HealthEntry(name: "YouTube", status: youtube),
         HealthEntry(name: "LLM", status: llm),
         HealthEntry(name: "Stimme (TTS)", status: tts)]
    }
}

struct HealthEntry: Identifiable {
    let name: String
    let status: HealthStatus
    var id: String { name }
}

/// `dj`: {speaking, text, kind}
struct DJStatus: Decodable, Sendable, Equatable {
    var speaking = false
    var text = ""
    var kind = ""

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        speaking = c.bool("speaking") ?? false
        text = c.string("text")
        kind = c.string("kind")
    }
}

/// Vollzustand (`GET /state`, Event `state`, Antwort der Player-Befehle).
struct PlayerSnapshot: Decodable, Sendable {
    var state: PlayState
    var track: Track?
    var queueItemID: String?
    var position: Double
    var duration: Double
    var volume: Double
    var shuffle: Bool
    var repeatMode: RepeatMode
    var djMode: Bool
    var queue: QueueState?
    var health: Health?
    var dj: DJStatus?
    var bpm: Double?
    var cacheBytes: Int?

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        state = PlayState(rawValue: c.string("state")) ?? .stopped
        track = c.first(Track.self, "track")
        queueItemID = c.first(String.self, "queue_item_id")
        position = c.double("position") ?? 0
        duration = c.double("duration") ?? track?.duration ?? 0
        volume = c.double("volume") ?? 100
        shuffle = c.bool("shuffle") ?? false
        repeatMode = RepeatMode(rawValue: c.string("repeat")) ?? .off
        djMode = c.bool("dj_mode") ?? false
        queue = c.first(QueueState.self, "queue")
        health = c.first(Health.self, "health")
        dj = c.first(DJStatus.self, "dj")
        bpm = c.double("bpm")
        cacheBytes = c.int("cache_bytes")
    }
}

// MARK: - Event-Nutzlasten

struct PositionPayload: Decodable, Sendable {
    var position: Double
    var duration: Double?
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        position = c.double("position") ?? 0
        duration = c.double("duration")
    }
}

struct TrackPayload: Decodable, Sendable {
    var track: Track?
    var queueItemID: String?
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        track = c.first(Track.self, "track")
        queueItemID = c.first(String.self, "queue_item_id")
    }
}

struct BeatPayload: Decodable, Sendable, Equatable {
    var bpm: Double = 0
    var phase: Double = 0
    var energy: Double = 0
    var drop: Bool = false

    init() {}

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        bpm = c.double("bpm") ?? 0
        phase = c.double("phase") ?? 0
        energy = c.double("energy") ?? 0
        drop = c.bool("drop") ?? false
    }
}

struct ChatPayload: Decodable, Sendable {
    var role: String
    var text: String
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        role = c.string("role", default: "assistant")
        text = c.string("text", "reply")
    }
}

struct DownloadPayload: Decodable, Sendable, Equatable {
    var ref: String
    var progress: Double
    var state: String
    var error: String?
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        ref = c.string("ref")
        progress = c.double("progress") ?? 0
        state = c.string("state", default: "running")
        error = c.first(String.self, "error")
    }
}

struct ErrorPayload: Decodable, Sendable {
    var message: String
    var location: String
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        message = c.string("message", "error", default: "Unbekannter Fehler")
        location = c.string("where")
    }
}

// MARK: - API-Antworten

struct PlayResponse: Decodable, Sendable {
    var item: QueueItem?
}

struct SearchResults: Decodable, Sendable {
    var jellyfin: [Track]
    var youtube: [Track]
    var file: [Track] = []
    var failedSources: [String] = []

    init(jellyfin: [Track] = [], youtube: [Track] = []) {
        self.jellyfin = jellyfin
        self.youtube = youtube
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        let r = (try? c.nestedContainer(keyedBy: AnyKey.self, forKey: AnyKey("results"))) ?? c
        jellyfin = r.first(LossyArray<Track>.self, "jellyfin")?.values ?? []
        failedSources = c.first([String].self, "failed_sources") ?? []
        file = r.first(LossyArray<Track>.self, "file")?.values ?? []
        youtube = r.first(LossyArray<Track>.self, "youtube")?.values ?? []
    }
}

struct AskResponse: Decodable, Sendable {
    var reply: String
    var actions: [JSONValue]
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        reply = c.string("reply", "text")
        actions = c.first([JSONValue].self, "actions") ?? []
    }
}

/// Liste aus `/library/*`, `/playlists`, `/history` …: akzeptiert ein nacktes
/// Array oder ein Objekt mit einem der ueblichen Listen-Schluessel.
struct ListPayload<Element: Decodable>: Decodable {
    var items: [Element]
    var total: Int?

    static var listKeys: [String] {
        ["items", "results", "tracks", "artists", "albums", "playlists", "entries", "history"]
    }

    init(from decoder: Decoder) throws {
        if let arr = try? LossyArray<Element>(from: decoder) {
            items = arr.values
            total = nil
            return
        }
        let c = try decoder.container(keyedBy: AnyKey.self)
        var found: [Element] = []
        for k in Self.listKeys {
            if let arr = c.first(LossyArray<Element>.self, k) { found = arr.values; break }
        }
        items = found
        total = c.int("total", "total_count")
    }
}

/// Eintrag aus der Jellyfin-Bibliothek (Kuenstler, Album, Playlist).
struct BrowseItem: Decodable, Hashable, Identifiable, Sendable {
    var id: String
    var name: String
    var artist: String
    var year: Int?
    var artworkURL: String
    var trackCount: Int?
    /// Optionale Artwork-Referenz (z. B. "jellyfin:<albumId>") fuer /artwork/{ref}.
    var artworkRef: String

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        id = c.string("id", "ref")
        name = c.string("name", "title", default: "Ohne Namen")
        artist = c.string("artist", "album_artist")
        year = c.int("year")
        artworkURL = c.string("artwork_url", "image_url")
        trackCount = c.int("track_count", "count", "child_count")
        artworkRef = c.string("ref", default: id.isEmpty ? "" : "jellyfin:\(id)")
    }
}

/// `GET /library/albums/{id}` bzw. `/library/playlists/{id}`.
struct CollectionDetail: Decodable, Sendable {
    var info: BrowseItem?
    var tracks: [Track]
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        info = c.first(BrowseItem.self, "album", "playlist", "info")
        tracks = c.first(LossyArray<Track>.self, "tracks", "items")?.values ?? []
    }
}

/// Lokale DjQwen-Playlist.
struct LocalPlaylist: Decodable, Hashable, Identifiable, Sendable {
    var name: String
    var tracks: [Track]
    var count: Int
    var id: String { name }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        name = c.string("name", "id")
        tracks = c.first(LossyArray<Track>.self, "tracks", "items")?.values ?? []
        count = c.int("count", "track_count") ?? tracks.count
    }
}

struct CacheEntry: Decodable, Hashable, Identifiable, Sendable {
    var ref: String
    var track: Track?
    var title: String
    var artist: String
    var bytes: Int
    var pinned: Bool
    var lastUsed: Double?
    var id: String { ref }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        track = c.first(Track.self, "track")
        ref = c.string("ref", default: track?.ref ?? "")
        title = c.string("title", default: track?.title ?? ref)
        artist = c.string("artist", default: track?.artist ?? "")
        bytes = c.int("bytes", "size", "size_bytes") ?? 0
        pinned = c.bool("pinned") ?? false
        lastUsed = c.double("last_used", "last_played", "accessed_at")
    }
}

struct CacheListing: Decodable, Sendable {
    var entries: [CacheEntry]
    var totalBytes: Int
    var limitBytes: Int?

    init(from decoder: Decoder) throws {
        if let arr = try? LossyArray<CacheEntry>(from: decoder) {
            entries = arr.values
            totalBytes = arr.values.reduce(0) { $0 + $1.bytes }
            limitBytes = nil
            return
        }
        let c = try decoder.container(keyedBy: AnyKey.self)
        entries = c.first(LossyArray<CacheEntry>.self, "entries", "items")?.values ?? []
        totalBytes = c.int("total_bytes", "bytes", "size_bytes", "cache_bytes")
            ?? entries.reduce(0) { $0 + $1.bytes }
        limitBytes = c.int("limit_bytes", "max_bytes")
    }
}

struct HistoryEntry: Decodable, Sendable {
    var track: Track
    var playedAt: Double?

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        if let t = c.first(Track.self, "track") {
            track = t
        } else {
            track = try Track(from: decoder)   // flacher Eintrag = Track selbst
        }
        playedAt = c.double("played_at", "ts", "time")
    }
}

// MARK: - Hilfen

/// m:ss bzw. h:mm:ss
func formatTime(_ seconds: Double) -> String {
    guard seconds.isFinite, seconds >= 0 else { return "0:00" }
    let s = Int(seconds)
    if s >= 3600 { return String(format: "%d:%02d:%02d", s / 3600, (s / 60) % 60, s % 60) }
    return String(format: "%d:%02d", s / 60, s % 60)
}

func formatBytes(_ bytes: Int) -> String {
    ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)
}
