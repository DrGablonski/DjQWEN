#if canImport(AppKit)
import AppKit
#endif
import Foundation
#if canImport(FoundationNetworking)
// Nur unter Linux (CI: ci/swift-e2e kompiliert diese Datei mit) – dort liegt URLSession hier.
import FoundationNetworking
#endif

/// Adresse + Token des laufenden Kerns.
struct CoreEndpoint: Sendable, Equatable {
    let port: Int
    let token: String

    var root: URL { URL(string: "http://127.0.0.1:\(port)")! }
    var apiBase: URL { root.appendingPathComponent("api/v1") }
    var healthURL: URL { root.appendingPathComponent("healthz") }

    var eventsURL: URL {
        var c = URLComponents(url: apiBase.appendingPathComponent("events"), resolvingAgainstBaseURL: false)!
        c.scheme = "ws"
        c.queryItems = [URLQueryItem(name: "token", value: token)]
        return c.url!
    }
}

enum APIError: LocalizedError {
    case offline
    case http(status: Int, message: String, code: String)
    case transport(String)
    case decoding(String)

    var errorDescription: String? {
        switch self {
        case .offline: return "DjQwen-Kern nicht erreichbar."
        case .http(let status, let message, _):
            return message.isEmpty ? "Kern-Fehler (HTTP \(status))" : message
        case .transport(let m): return "Verbindung fehlgeschlagen: \(m)"
        case .decoding(let m): return "Unerwartete Antwort vom Kern: \(m)"
        }
    }
}

/// HTTP-Client fuer die API v1 (Routen: tests/test_contracts.py). Zustandslos, Sendable.
struct APIClient: Sendable {
    let endpoint: CoreEndpoint
    private let session: URLSession

    init(endpoint: CoreEndpoint) {
        self.endpoint = endpoint
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 30
        cfg.timeoutIntervalForResource = 120
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        self.session = URLSession(configuration: cfg)
    }

    // MARK: Basis

    /// Pfadsegment sicher kodieren (Refs enthalten ":"; "/" und "?" muessen raus).
    static func segment(_ s: String) -> String {
        var allowed = CharacterSet.urlPathAllowed
        allowed.remove(charactersIn: "/?#%")
        return s.addingPercentEncoding(withAllowedCharacters: allowed) ?? s
    }

    private func makeRequest(_ method: String, _ path: String,
                             query: [URLQueryItem] = [], body: Data? = nil) throws -> URLRequest {
        // path beginnt mit "/" und ist bereits segment-kodiert.
        guard var comps = URLComponents(string: endpoint.apiBase.absoluteString + path) else {
            throw APIError.transport("Ungueltiger Pfad \(path)")
        }
        if !query.isEmpty {
            comps.queryItems = query
            // "+" wuerde serverseitig als Leerzeichen gelesen
            comps.percentEncodedQuery = comps.percentEncodedQuery?
                .replacingOccurrences(of: "+", with: "%2B")
        }
        guard let url = comps.url else { throw APIError.transport("Ungueltige URL \(path)") }
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue("Bearer \(endpoint.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        if let body {
            req.httpBody = body
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return req
    }

    private func perform(_ req: URLRequest) async throws -> Data {
        let result: (Data, URLResponse)
        do {
            result = try await session.data(for: req)
        } catch is CancellationError {
            throw CancellationError()
        } catch let e as URLError where e.code == .cancelled {
            throw CancellationError()
        } catch {
            throw APIError.transport(error.localizedDescription)
        }
        let (data, response) = result
        guard let http = response as? HTTPURLResponse else { throw APIError.transport("Keine HTTP-Antwort") }
        guard (200..<300).contains(http.statusCode) else {
            var message = ""
            var code = ""
            if let obj = try? JSONDecoder().decode([String: JSONValue].self, from: data) {
                message = obj["error"]?.stringValue ?? obj["message"]?.stringValue ?? ""
                code = obj["code"]?.stringValue ?? ""
            }
            if message.isEmpty, let text = String(data: data, encoding: .utf8) {
                message = String(text.prefix(200))
            }
            throw APIError.http(status: http.statusCode, message: message, code: code)
        }
        return data
    }

    private func decode<T: Decodable>(_ type: T.Type, _ data: Data) throws -> T {
        do {
            return try JSONDecoder().decode(T.self, from: data)
        } catch {
            throw APIError.decoding(String(String(describing: error).prefix(300)))
        }
    }

    func get<T: Decodable>(_ path: String, query: [URLQueryItem] = [], as type: T.Type = T.self) async throws -> T {
        try decode(T.self, try await perform(try makeRequest("GET", path, query: query)))
    }

    func send<T: Decodable>(_ method: String, _ path: String, body: [String: JSONValue]? = nil,
                            as type: T.Type = T.self) async throws -> T {
        let data = try body.map { try JSONEncoder().encode($0) }
        return try decode(T.self, try await perform(try makeRequest(method, path, body: data)))
    }

    /// Befehl ohne interessierende Antwort.
    func fire(_ method: String, _ path: String, body: [String: JSONValue]? = nil) async throws {
        let data = try body.map { try JSONEncoder().encode($0) }
        _ = try await perform(try makeRequest(method, path, body: data))
    }

    private static func limitQuery(limit: Int?, offset: Int? = nil) -> [URLQueryItem] {
        var q: [URLQueryItem] = []
        if let limit { q.append(URLQueryItem(name: "limit", value: String(limit))) }
        if let offset { q.append(URLQueryItem(name: "offset", value: String(offset))) }
        return q
    }

    // MARK: Zustand & Player

    func healthz() async -> Bool {
        var req = URLRequest(url: endpoint.healthURL, timeoutInterval: 2)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        let result: (Data, URLResponse)? = try? await session.data(for: req)
        guard let result else { return false }
        return (result.1 as? HTTPURLResponse)?.statusCode == 200
    }

    func state() async throws -> PlayerSnapshot { try await get("/state") }

    /// action: play | pause | toggle | next | previous | stop
    func player(_ action: String) async throws -> PlayerSnapshot {
        try await send("POST", "/player/\(action)")
    }

    func seek(_ seconds: Double) async throws -> PlayerSnapshot {
        try await send("POST", "/player/seek", body: ["position": .number(seconds)])
    }

    func setVolume(_ percent: Double) async throws -> PlayerSnapshot {
        try await send("POST", "/player/volume", body: ["volume": .number(percent.rounded())])
    }

    func setMode(shuffle: Bool? = nil, repeatMode: RepeatMode? = nil, djMode: Bool? = nil) async throws -> PlayerSnapshot {
        var body: [String: JSONValue] = [:]
        if let shuffle { body["shuffle"] = .bool(shuffle) }
        if let repeatMode { body["repeat"] = .string(repeatMode.rawValue) }
        if let djMode { body["dj_mode"] = .bool(djMode) }
        return try await send("POST", "/player/mode", body: body)
    }

    enum When: String { case now, next, end, radio }

    func play(ref: String? = nil, query: String? = nil, when: When) async throws -> PlayResponse {
        var body: [String: JSONValue] = ["when": .string(when.rawValue)]
        if let ref { body["ref"] = .string(ref) }
        if let query { body["query"] = .string(query) }
        return try await send("POST", "/play", body: body)
    }

    // MARK: Suche & Queue

    func search(_ q: String, source: String = "all", limit: Int = 25) async throws -> SearchResults {
        try await get("/search", query: [
            URLQueryItem(name: "q", value: q),
            URLQueryItem(name: "source", value: source),
            URLQueryItem(name: "limit", value: String(limit)),
        ])
    }

    func editQueue(_ action: String, _ values: [String] = []) async throws -> QueueState {
        try await send("POST", "/queue/edit", body: [
            "action": .string(action), "values": .array(values.map(JSONValue.string))
        ])
    }

    func queue() async throws -> QueueState { try await get("/queue") }

    func clearQueue() async throws -> QueueState { try await send("DELETE", "/queue") }

    func removeFromQueue(_ id: String) async throws -> QueueState {
        try await send("DELETE", "/queue/\(Self.segment(id))")
    }

    func moveInQueue(_ id: String, to index: Int) async throws -> QueueState {
        try await send("POST", "/queue/\(Self.segment(id))/move", body: ["index": .number(Double(index))])
    }

    // MARK: Bibliothek (Jellyfin)

    /// kind: artists | albums | playlists | recent | random
    func library(_ kind: String, limit: Int = 200, offset: Int = 0,
                 extra: [URLQueryItem] = []) async throws -> ListPayload<BrowseItem> {
        try await get("/library/\(kind)", query: Self.limitQuery(limit: limit, offset: offset) + extra)
    }

    func libraryTracks(_ kind: String, limit: Int = 100) async throws -> ListPayload<Track> {
        try await get("/library/\(kind)", query: Self.limitQuery(limit: limit))
    }

    func album(_ id: String) async throws -> CollectionDetail {
        try await get("/library/albums/\(Self.segment(id))")
    }

    func jellyfinPlaylist(_ id: String) async throws -> CollectionDetail {
        try await get("/library/playlists/\(Self.segment(id))")
    }

    // MARK: Lokale Playlists

    func playlists() async throws -> ListPayload<LocalPlaylist> { try await get("/playlists") }

    func playlist(_ name: String) async throws -> LocalPlaylist {
        try await get("/playlists/\(Self.segment(name))")
    }

    func createPlaylist(_ name: String) async throws {
        try await fire("POST", "/playlists", body: ["name": .string(name)])
    }

    func deletePlaylist(_ name: String) async throws {
        try await fire("DELETE", "/playlists/\(Self.segment(name))")
    }

    func addToPlaylist(_ name: String, ref: String) async throws {
        try await fire("POST", "/playlists/\(Self.segment(name))/tracks", body: ["ref": .string(ref)])
    }

    func removeFromPlaylist(_ name: String, ref: String) async throws {
        try await fire("DELETE", "/playlists/\(Self.segment(name))/tracks/\(Self.segment(ref))")
    }

    // MARK: Cache, Verlauf, Statistik

    func cache() async throws -> CacheListing { try await get("/cache") }

    func pin(_ ref: String, _ pinned: Bool) async throws {
        try await fire("POST", "/cache/\(Self.segment(ref))/pin", body: ["pinned": .bool(pinned)])
    }

    func deleteCached(_ ref: String) async throws {
        try await fire("DELETE", "/cache/\(Self.segment(ref))")
    }

    func history(limit: Int = 200) async throws -> ListPayload<HistoryEntry> {
        try await get("/history", query: Self.limitQuery(limit: limit))
    }

    func stats() async throws -> JSONValue { try await get("/stats") }

    // MARK: DJ & Einstellungen

    func clearChat() async throws {
        try await fire("DELETE", "/dj/ask")
    }

    func ask(_ text: String) async throws -> AskResponse {
        try await send("POST", "/dj/ask", body: ["text": .string(text)])
    }

    func settings() async throws -> [String: JSONValue] { try await get("/settings") }

    func patchSettings(_ changes: [String: JSONValue]) async throws -> [String: JSONValue] {
        try await send("PATCH", "/settings", body: changes)
    }

    // MARK: Artwork

    #if canImport(AppKit)   // NSImage gibt es nur am Mac; der Linux-CI-Build laesst das weg.
    func artwork(ref: String, size: Int) async throws -> NSImage {
        let req = try makeRequest("GET", "/artwork/\(Self.segment(ref))",
                                  query: [URLQueryItem(name: "size", value: String(size))])
        let data = try await perform(req)
        guard let img = NSImage(data: data) else { throw APIError.decoding("Kein Bild") }
        return img
    }
    #endif
}
