import AppKit
import Foundation
import Observation
import SwiftUI

/// Seiten der Sidebar.
enum SidebarItem: String, Hashable, CaseIterable, Identifiable {
    case nowPlaying, search, artists, albums, jellyfinPlaylists, recent, myPlaylists, history, cache, ask, settings

    var id: String { rawValue }

    var title: String {
        switch self {
        case .nowPlaying: return "Jetzt läuft"
        case .search: return "Suche"
        case .artists: return "Künstler"
        case .albums: return "Alben"
        case .jellyfinPlaylists: return "Playlists"
        case .recent: return "Zuletzt hinzugefügt"
        case .myPlaylists: return "Meine Playlists"
        case .history: return "Verlauf & Statistik"
        case .cache: return "Cache & Downloads"
        case .ask: return "Frag DjQwen"
        case .settings: return "Einstellungen"
        }
    }

    var symbol: String {
        switch self {
        case .nowPlaying: return "play.circle"
        case .search: return "magnifyingglass"
        case .artists: return "music.mic"
        case .albums: return "square.stack"
        case .jellyfinPlaylists: return "music.note.list"
        case .recent: return "clock.badge"
        case .myPlaylists: return "star.square.on.square"
        case .history: return "chart.bar.xaxis"
        case .cache: return "arrow.down.circle"
        case .ask: return "bubble.left.and.text.bubble.right"
        case .settings: return "gearshape"
        }
    }
}

struct ChatMessage: Identifiable, Equatable {
    enum Role { case user, assistant, system }
    let id = UUID()
    let role: Role
    let text: String
    var actions: [String] = []
}

struct Toast: Identifiable, Equatable {
    let id = UUID()
    let text: String
    let isError: Bool
}

/// Einzige Wahrheit fuer die UI. Haelt Sidecar, API-Client und Ereignisstrom
/// zusammen und spiegelt den Kernzustand (§5). Alle Befehle sind fire-and-forget;
/// Fehler landen als Toast.
@Observable
@MainActor
final class AppStore {
    // MARK: Verbindung
    let sidecar: SidecarManager
    private(set) var api: APIClient?
    private(set) var liveConnected = false
    @ObservationIgnored private var events: EventStream?

    // MARK: Kernzustand
    private(set) var playState: PlayState = .stopped
    private(set) var track: Track?
    private(set) var queueItemID: String?
    private(set) var duration: Double = 0
    private(set) var volume: Double = 100
    private(set) var shuffle = false
    private(set) var repeatMode: RepeatMode = .off
    private(set) var djMode = false
    private(set) var queue = QueueState()
    private(set) var health = Health()
    private(set) var dj = DJStatus()
    private(set) var bpm: Double = 0
    private(set) var cacheBytes = 0
    private(set) var downloads: [String: DownloadPayload] = [:]

    // Position: Anker + Wanduhr -> interpoliert zwischen 1-Hz-Events.
    private(set) var positionAnchor: Double = 0
    private(set) var positionAnchorDate = Date()

    // Beat (fuer den Baeren)
    private(set) var beat = BeatPayload()
    private(set) var beatDate = Date()
    private(set) var beatCounter = 0
    private(set) var lastDrop: Date?

    // MARK: UI-Zustand
    var selection: SidebarItem? = .nowPlaying
    var searchText = ""
    /// Wird hochgezaehlt, wenn ⌘F das Suchfeld fokussieren soll.
    private(set) var searchFocusRequest = 0
    private(set) var chat: [ChatMessage] = []
    private(set) var chatBusy = false
    private(set) var toast: Toast?
    private(set) var localPlaylists: [LocalPlaylist] = []
    /// Wird hochgezaehlt, wenn sich Bibliotheksdaten geaendert haben (Views laden neu).
    private(set) var dataRevision = 0

    @ObservationIgnored private var volumeTask: Task<Void, Never>?
    @ObservationIgnored private var toastTask: Task<Void, Never>?
    let nowPlaying: NowPlayingController
    private let sleepBlocker: SleepBlocker

    init() {
        sidecar = SidecarManager()
        nowPlaying = NowPlayingController()
        sleepBlocker = SleepBlocker()
        sidecar.onReady = { [weak self] ep in self?.connect(ep) }
        sidecar.onLost = { [weak self] in self?.disconnect() }
        nowPlaying.attach(to: self)
    }

    func start() {
        sidecar.start()
    }

    // MARK: - Verbindung

    var isOnline: Bool { api != nil }

    private func connect(_ ep: CoreEndpoint) {
        events?.stop()
        let client = APIClient(endpoint: ep)
        api = client
        let stream = EventStream(
            url: ep.eventsURL,
            onEvent: { [weak self] ev in self?.apply(ev) },
            onConnectionChange: { [weak self] up in
                guard let self else { return }
                self.liveConnected = up
                if up { self.refreshState() }
            })
        events = stream
        stream.start()
        refreshState()
        refreshPlaylists()
        dataRevision += 1
    }

    private func disconnect() {
        events?.stop()
        events = nil
        api = nil
        liveConnected = false
        undoIDs = nil
        if playState == .playing { freezePosition() }
        playState = .stopped
        syncSystem()
    }

    /// API oder Fehler – fuer Lade-Views.
    func requireAPI() throws -> APIClient {
        guard let api else { throw APIError.offline }
        return api
    }

    func refreshState() {
        guard let api else { return }
        Task {
            do { apply(snapshot: try await api.state()) } catch { report(error) }
        }
    }

    // MARK: - Ereignisse

    private func apply(_ event: CoreEvent) {
        switch event {
        case .state(let s):
            apply(snapshot: s)
        case .position(let p):
            setPosition(p.position)
            if let d = p.duration, d > 0 { duration = d }
            syncSystem(positionOnly: true)
        case .track(let t):
            track = t.track
            queueItemID = t.queueItemID
            duration = t.track?.duration ?? 0
            setPosition(0)
            beatCounter = 0
            syncSystem()
        case .queue(let q):
            queue = q
        case .beat(let b):
            applyBeat(b)
        case .dj(let d):
            dj = d
        case .djMessage(let m):
            if !m.text.isEmpty {
                // Antworten auf eigene Fragen kommen auch per HTTP – Dubletten vermeiden.
                if chat.last?.role != .assistant || chat.last?.text != m.text {
                    chat.append(ChatMessage(role: m.role == "user" ? .user : .assistant, text: m.text))
                }
            }
        case .download(let d):
            if d.state == "running" {
                downloads[d.ref] = d
            } else {
                downloads[d.ref] = nil
                if d.state == "error" { showToast("Download fehlgeschlagen: \(d.error ?? d.ref)", error: true) }
                if d.state == "done" { dataRevision += 1 }
            }
        case .health(let h):
            health = h
        case .error(let e):
            showToast(e.location.isEmpty ? e.message : "\(e.message) (\(e.location))", error: true)
        case .unknown:
            break
        }
    }

    func apply(snapshot s: PlayerSnapshot) {
        let trackChanged = s.track?.ref != track?.ref
        playState = s.state
        track = s.track
        queueItemID = s.queueItemID
        duration = s.duration
        volume = s.volume
        shuffle = s.shuffle
        repeatMode = s.repeatMode
        djMode = s.djMode
        if let q = s.queue { queue = q }
        if let h = s.health { health = h }
        if let d = s.dj { dj = d }
        if let b = s.bpm { bpm = b }
        if let c = s.cacheBytes { cacheBytes = c }
        setPosition(s.position)
        if trackChanged { beatCounter = 0 }
        sleepBlocker.setActive(playState == .playing)
        syncSystem()
    }

    private func applyBeat(_ b: BeatPayload) {
        let now = Date()
        // Phasen-Umbruch -> neuer Schlag (fuer Posen-Wechsel im Takt).
        let predicted = beat.phase + now.timeIntervalSince(beatDate) * max(beat.bpm, 0) / 60
        if predicted >= 1 || b.phase + 0.5 < beat.phase {
            beatCounter += max(1, Int(predicted))
        }
        if b.drop && !beat.drop { lastDrop = now }
        beat = b
        beatDate = now
        if b.bpm > 0 { bpm = b.bpm }
    }

    // MARK: - Position

    private func setPosition(_ p: Double) {
        positionAnchor = max(0, p)
        positionAnchorDate = Date()
    }

    private func freezePosition() {
        setPosition(position(at: Date()))
    }

    /// Interpolierte Abspielposition zum Zeitpunkt `date`.
    func position(at date: Date) -> Double {
        guard playState == .playing else { return positionAnchor }
        let p = positionAnchor + max(0, date.timeIntervalSince(positionAnchorDate))
        return duration > 0 ? min(p, duration) : p
    }

    /// Kontinuierliche Schlagposition (Ganzzahl = Schlag) fuer die Baer-Animation.
    func beatPosition(at date: Date) -> Double {
        guard beat.bpm > 0 else { return 0 }
        let elapsed = min(2, max(0, date.timeIntervalSince(beatDate)))
        return Double(beatCounter) + beat.phase + elapsed * beat.bpm / 60
    }

    var isPlaying: Bool { playState == .playing }

    // MARK: - Befehle (Player)

    private func run(_ op: @escaping (APIClient) async throws -> PlayerSnapshot) {
        guard let api else { showToast("DjQwen-Kern nicht erreichbar.", error: true); return }
        Task {
            do { apply(snapshot: try await op(api)) } catch { report(error) }
        }
    }

    /// Befehl ohne Zustandsantwort; `then` laeuft nach Erfolg auf dem MainActor.
    private func runVoid(_ op: @escaping (APIClient) async throws -> Void,
                         then: (() -> Void)? = nil) {
        guard let api else { showToast("DjQwen-Kern nicht erreichbar.", error: true); return }
        Task {
            do {
                try await op(api)
                then?()
            } catch {
                report(error)
            }
        }
    }

    func togglePlay() {
        // Optimistisch umschalten, damit die UI sofort reagiert.
        if playState == .playing {
            freezePosition()
            playState = .paused
        } else if track != nil {
            setPosition(positionAnchor)
            playState = .playing
        }
        syncSystem()
        run { try await $0.player("toggle") }
    }

    func play() { run { try await $0.player("play") } }
    func pause() { run { try await $0.player("pause") } }
    func next() { run { try await $0.player("next") } }
    func previous() { run { try await $0.player("previous") } }
    func stop() { run { try await $0.player("stop") } }

    func seek(to seconds: Double) {
        setPosition(seconds)
        syncSystem(positionOnly: true)
        run { try await $0.seek(seconds) }
    }

    func skip(by delta: Double) {
        let target = max(0, min(position(at: Date()) + delta, max(duration - 1, 0)))
        seek(to: target)
    }

    /// Lautstaerke 0–300 %; waehrend des Ziehens entprellt (120 ms).
    func setVolume(_ v: Double) {
        volume = min(300, max(0, v))
        volumeTask?.cancel()
        let value = volume
        volumeTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(120))
            guard let self, !Task.isCancelled, let api = self.api else { return }
            do { _ = try await api.setVolume(value) } catch { self.report(error) }
        }
    }

    func toggleShuffle() {
        shuffle.toggle()
        let v = shuffle
        run { try await $0.setMode(shuffle: v) }
    }

    func cycleRepeat() {
        repeatMode = repeatMode.next
        let v = repeatMode
        run { try await $0.setMode(repeatMode: v) }
    }

    func setDJMode(_ on: Bool) {
        djMode = on
        run { try await $0.setMode(djMode: on) }
    }

    // MARK: - Befehle (Queue/Abspielen)

    func play(_ track: Track, when: APIClient.When) {
        let label: String
        switch when {
        case .now: label = "Wiedergabe angefordert"
        case .radio: label = "Starttitel für den DJ"
        case .next: label = "Als Nächstes"
        case .end: label = "Hinten angestellt"
        }
        runVoid({ api in
            _ = try await api.play(ref: track.ref, when: when)
        }, then: { [weak self] in
            if when == .radio { BaerReactions.shared.wish() }
            self?.showToast("\(label): \(track.displayLine)", error: false)
        })
    }

    func play(query: String, when: APIClient.When) {
        runVoid { _ = try await $0.play(query: query, when: when) }
    }

    private(set) var favorites: [Track] = []
    private var undoIDs: [String]?
    var canUndoQueue: Bool { undoIDs == queue.items.map(\.id) }

    func startRadio(_ query: String) {
        let clean = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { focusSearch(); return }
        runVoid({ api in
            _ = try await api.play(query: clean, when: .radio)
            BaerReactions.shared.wish()
        })
    }

    private func editQueue(_ action: String, _ values: [String], success: String? = nil) {
        runVoid({ api in
            let updated = try await api.editQueue(action, values)
            self.queue = updated
            self.undoIDs = action == "remove" ? updated.items.map(\.id) : nil
            if let success { self.showToast(success, error: false) }
        })
    }

    func playAll(_ tracks: [Track], shuffled: Bool = false) {
        guard !tracks.isEmpty else { return }
        editQueue("replace", (shuffled ? tracks.shuffled() : tracks).map(\.ref))
    }

    func enqueueAll(_ tracks: [Track], next: Bool = false) {
        guard !tracks.isEmpty else { return }
        editQueue(next ? "next" : "end", tracks.map(\.ref), success: "\(tracks.count) Titel übernommen")
    }

    func playQueued(_ item: QueueItem) { editQueue("play", [item.id]) }
    func undoQueue() { if canUndoQueue { editQueue("undo", []) } }
    func removeQueued(_ items: [QueueItem]) {
        if !items.isEmpty { editQueue("remove", items.map(\.id)) }
    }

    func removeFromQueue(_ item: QueueItem) { removeQueued([item]) }

    /// Verschieben aus `List.onMove` (IndexSet + Ziel im Vorher-Index).
    func moveQueue(from source: IndexSet, to destination: Int) {
        guard let from = source.first, queue.items.indices.contains(from) else { return }
        let item = queue.items[from]
        // Der Kern verschiebt je Aufruf genau einen Eintrag -> auch optimistisch nur einen.
        queue.items.move(fromOffsets: IndexSet(integer: from), toOffset: destination)
        let finalIndex = queue.items.firstIndex(where: { $0.id == item.id }) ?? destination
        guard let api else { return }
        Task {
            do { queue = try await api.moveInQueue(item.id, to: finalIndex) } catch { report(error); refreshState() }
        }
    }

    func clearQueue() { removeQueued(queue.items) }

    func like(_ track: Track) {
        let liked = favorites.contains { $0.ref == track.ref }
        runVoid({ api in
            if liked {
                try await api.removeFromPlaylist("Favoriten", ref: track.ref)
            } else {
                if !self.localPlaylists.contains(where: { $0.name == "Favoriten" }) {
                    try await api.createPlaylist("Favoriten")
                }
                try await api.addToPlaylist("Favoriten", ref: track.ref)
            }
        }, then: {
            self.refreshPlaylists()
            self.bumpRevision()
            if !liked { BaerReactions.shared.like() }
            self.showToast(liked ? "Aus Favoriten entfernt" : "In Favoriten gespeichert", error: false)
        })
    }

    // MARK: - Playlists

    func refreshPlaylists() {
        guard let api else { return }
        Task {
            do {
                localPlaylists = try await api.playlists().items
                if localPlaylists.contains(where: { $0.name == "Favoriten" }) {
                    favorites = try await api.playlist("Favoriten").tracks
                } else {
                    favorites = []
                }
            } catch { report(error) }
        }
    }

    func addToPlaylist(_ track: Track, playlist: String) {
        runVoid({ api in
            try await api.addToPlaylist(playlist, ref: track.ref)
        }, then: { [weak self] in
            self?.showToast("Zu „\(playlist)“ hinzugefügt", error: false)
            self?.refreshPlaylists()
            self?.bumpRevision()
        })
    }

    func createPlaylist(_ name: String, adding track: Track? = nil) {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return }
        runVoid({ api in
            try await api.createPlaylist(clean)
            if let track { try await api.addToPlaylist(clean, ref: track.ref) }
        }, then: { [weak self] in
            self?.refreshPlaylists()
            self?.bumpRevision()
        })
    }

    func deletePlaylist(_ name: String) {
        runVoid({ api in
            try await api.deletePlaylist(name)
        }, then: { [weak self] in
            self?.refreshPlaylists()
            self?.bumpRevision()
        })
    }

    func removeFromPlaylist(_ name: String, track: Track) {
        runVoid({ api in
            try await api.removeFromPlaylist(name, ref: track.ref)
        }, then: { [weak self] in
            self?.bumpRevision()
        })
    }

    // MARK: - Cache

    func setPinned(_ ref: String, _ pinned: Bool) {
        runVoid({ api in
            try await api.pin(ref, pinned)
        }, then: { [weak self] in
            self?.bumpRevision()
        })
    }

    func deleteCached(_ ref: String) {
        runVoid({ api in
            try await api.deleteCached(ref)
        }, then: { [weak self] in
            self?.bumpRevision()
        })
    }

    func bumpRevision() { dataRevision += 1 }

    // MARK: - Frag DjQwen

    func ask(_ text: String) {
        let clean = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, !chatBusy else { return }
        chat.append(ChatMessage(role: .user, text: clean))
        guard let api else {
            chat.append(ChatMessage(role: .system, text: "Der DjQwen-Kern ist gerade nicht erreichbar."))
            return
        }
        chatBusy = true
        Task {
            defer { chatBusy = false }
            do {
                let r = try await api.ask(clean)
                if r.actions.contains(where: { $0.objectValue?["action"]?.stringValue == "create_playlist" }) {
                    refreshPlaylists()
                    bumpRevision()
                }
                if r.actions.contains(where: { $0.objectValue?["action"]?.stringValue == "play" }) {
                    BaerReactions.shared.wish()
                }
                let actions = r.actions.compactMap(Self.describeAction)
                if !r.reply.isEmpty || !actions.isEmpty {
                    if chat.last?.role == .assistant, chat.last?.text == r.reply {
                        // schon per Event angekommen
                    } else {
                        chat.append(ChatMessage(role: .assistant, text: r.reply, actions: actions))
                    }
                }
            } catch {
                chat.append(ChatMessage(role: .system, text: error.localizedDescription))
            }
        }
    }

    func clearChat() {
        guard !chatBusy else { return }
        guard let api else { chat.removeAll(); return }
        chatBusy = true
        Task {
            defer { chatBusy = false }
            do {
                try await api.clearChat()
                chat.removeAll()
            } catch { report(error) }
        }
    }

    /// Aktion aus `/dj/ask` als kurze Zeile ("play: Daft Punk – One More Time").
    private static func describeAction(_ a: JSONValue) -> String? {
        if let s = a.stringValue { return s }
        guard let o = a.objectValue else { return nil }
        // Kern-Format: {"action": name, ...args} (dj/assistant.py); aeltere Formen tolerieren.
        let name = o["action"]?.stringValue ?? o["tool"]?.stringValue ?? o["name"]?.stringValue
            ?? o["type"]?.stringValue ?? "Aktion"
        if let summary = o["summary"]?.stringValue ?? o["text"]?.stringValue { return "\(name): \(summary)" }
        if o["action"] != nil {
            let skip: Set<String> = ["action", "ref", "ok", "error"]
            let parts: [String] = o.sorted { $0.key < $1.key }.compactMap { entry -> String? in
                guard !skip.contains(entry.key), let text = entry.value.stringValue else { return nil }
                return entry.key == "title" ? text : "\(entry.key) \(text)"
            }
            return parts.isEmpty ? name : "\(name): \(parts.joined(separator: ", "))"
        }
        if let args = o["args"]?.objectValue ?? o["arguments"]?.objectValue {
            let parts = args.sorted { $0.key < $1.key }.compactMap { k, v in v.stringValue.map { "\(k)=\($0)" } }
            return "\(name)(\(parts.joined(separator: ", ")))"
        }
        return name
    }

    // MARK: - UI-Helfer

    func focusSearch() {
        selection = .search
        searchFocusRequest += 1
    }

    func showToast(_ text: String, error: Bool) {
        let t = Toast(text: text, isError: error)
        toast = t
        toastTask?.cancel()
        toastTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(error ? 5 : 2.5))
            guard let self, !Task.isCancelled, self.toast?.id == t.id else { return }
            self.toast = nil
        }
    }

    func dismissToast() { toast = nil }

    func report(_ error: Error) {
        if error is CancellationError { return }
        showToast(error.localizedDescription, error: true)
    }

    // MARK: - System (Now Playing, Sleep)

    private func syncSystem(positionOnly: Bool = false) {
        sleepBlocker.setActive(playState == .playing)
        nowPlaying.update(positionOnly: positionOnly)
    }

    /// Kernstatus fuer Anzeigen ("Kern nicht erreichbar" …).
    var coreProblem: String? {
        if isOnline { return nil }
        return sidecar.statusText
    }
}
