import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

// Testtreiber: faehrt die echten App-Klassen (APIClient, EventStream, Models) gegen einen
// laufenden Kern. Adresse aus DJQWEN_E2E_PORT (gesetzt von ci/e2e/stack.py); Kern laeuft mit
// --insecure, das Token ist also leer. Jeder Schritt ist unabhaengig und raeumt vorher auf.

struct E2EFailure: Error, CustomStringConvertible {
    let description: String
}

func expect(_ cond: @autoclosure () -> Bool, _ msg: @autoclosure () -> String,
            file: StaticString = #fileID, line: UInt = #line) throws {
    if !cond() { throw E2EFailure(description: "\(msg()) (\(file):\(line))") }
}

/// Sammelt alle Ereignisse des EventStream (laeuft wie in der App auf dem MainActor).
@MainActor
final class Recorder {
    var events: [CoreEvent] = []
    var connected = false
    var connectionChanges = 0

    var trackTitles: [String] {
        events.compactMap { if case .track(let p) = $0 { return p.track?.title } else { return nil } }
    }

    func typeName(_ e: CoreEvent) -> String {
        switch e {
        case .state: return "state"
        case .position: return "position"
        case .track: return "track"
        case .queue: return "queue"
        case .beat: return "beat"
        case .dj: return "dj"
        case .djMessage: return "dj_message"
        case .download: return "download"
        case .health: return "health"
        case .error: return "error"
        case .unknown(let t): return "unknown:\(t)"
        }
    }

    var types: Set<String> { Set(events.map(typeName)) }
}

@MainActor
func waitUntil(_ what: String, timeout: Double = 20, _ cond: () async throws -> Bool) async throws {
    let end = Date().addingTimeInterval(timeout)
    while Date() < end {
        if try await cond() { return }
        try await Task.sleep(nanoseconds: 50_000_000)
    }
    throw E2EFailure(description: "Timeout: \(what)")
}

@main
struct DjQwenE2E {
    @MainActor
    static func main() async {
        guard let portText = ProcessInfo.processInfo.environment["DJQWEN_E2E_PORT"],
              let port = Int(portText) else {
            print("DJQWEN_E2E_PORT fehlt – bitte ueber ci/e2e/stack.py starten")
            exit(2)
        }
        let endpoint = CoreEndpoint(port: port, token: "")
        let api = APIClient(endpoint: endpoint)
        let rec = Recorder()
        let stream = EventStream(url: endpoint.eventsURL,
                                 onEvent: { rec.events.append($0) },
                                 onConnectionChange: { up in rec.connected = up; rec.connectionChanges += 1 })

        var failures = 0
        func step(_ name: String, _ body: () async throws -> Void) async {
            let t0 = Date()
            do {
                _ = try? await api.player("stop")
                _ = try? await api.clearQueue()
                try await body()
                print(String(format: "  ok    %-44@ %5.2f s", name as NSString, Date().timeIntervalSince(t0)))
            } catch {
                failures += 1
                print("  FAIL  \(name): \(error)")
            }
        }

        func jellyfinTrack(_ title: String) async throws -> Track {
            // SearchResults der App kennt nur jellyfin/youtube (API-Vertrag) –
            // die Schritte nutzen deshalb die Titel des Fake-Jellyfin.
            let r = try await api.search(title, source: "jellyfin")
            guard let t = r.jellyfin.first(where: { $0.title == title }) else {
                throw E2EFailure(description: "\(title) nicht in der Jellyfin-Suche")
            }
            return t
        }

        print("Swift-E2E gegen \(endpoint.root)")

        await step("healthz + state (PlayerSnapshot, Health)") {
            let healthy = await api.healthz()
            try expect(healthy, "healthz nicht ok")
            let st = try await api.state()
            try expect(st.state == .stopped, "state \(st.state)")
            try expect(st.health?.jellyfin.ok == true, "Jellyfin-Health \(String(describing: st.health))")
            try expect(st.health?.llm.ok == true, "LLM-Health")
            try expect(st.health?.audio.ok == nil, "Audio sollte unbekannt sein (--no-audio)")
            try expect(st.volume > 0, "volume")
            try expect(st.queue != nil, "queue fehlt im Snapshot")
        }

        await step("EventStream verbindet, erstes Ereignis = state") {
            stream.start()
            try await waitUntil("WebSocket verbunden") { rec.connected && !rec.events.isEmpty }
            guard case .state = rec.events[0] else {
                throw E2EFailure(description: "erstes Ereignis: \(rec.typeName(rec.events[0]))")
            }
        }

        await step("Suche (SearchResults) jellyfin + youtube") {
            let files = try await api.search("Testband")
            try expect(files.file.contains { $0.title == "Alpha" }, "Lokale Treffer fehlen")
            let r = try await api.search("Nightcall")
            try expect(r.jellyfin.map(\.ref) == ["jellyfin:t1"], "jellyfin \(r.jellyfin.map(\.ref))")
            let t = r.jellyfin[0]
            try expect(t.artist == "Kavinsky" && t.album == "OutRun" && t.source == .jellyfin,
                       "Track-Felder \(t)")
            try expect(t.duration > 0 && !t.artworkURL.isEmpty, "duration/artwork_url")
            try expect(r.youtube.count == 2 && r.youtube.allSatisfy { $0.source == .youtube },
                       "youtube \(r.youtube.map(\.ref))")
        }

        await step("play now + Queue (QueueState, move, remove, clear)") {
            let t1 = try await jellyfinTrack("Nightcall")
            let resp = try await api.play(ref: t1.ref, when: .now)
            try expect(resp.item?.track.ref == "jellyfin:t1", "PlayResponse \(String(describing: resp.item))")
            try await waitUntil("Nightcall laeuft") { rec.trackTitles.contains("Nightcall") }
            _ = try await api.player("pause")
            for title in ["Midnight City", "Tech Noir"] {
                _ = try await api.play(ref: try await jellyfinTrack(title).ref, when: .end)
            }
            var q = try await api.queue()
            try expect(q.items.map(\.track.title) == ["Midnight City", "Tech Noir"],
                       "queue \(q.items.map(\.track.title))")
            try expect(q.items.allSatisfy { !$0.id.isEmpty && $0.origin == "user" && $0.addedAt > 0 },
                       "QueueItem-Felder")
            let saved = q.items
            q = try await api.editQueue("remove", saved.map(\.id))
            try expect(q.items.isEmpty, "Mehrfachauswahl")
            q = try await api.editQueue("undo")
            try expect(q.items == saved, "Entfernen rückgängig")
            q = try await api.moveInQueue(q.items[1].id, to: 0)
            try expect(q.items.map(\.track.title) == ["Tech Noir", "Midnight City"], "move")
            q = try await api.removeFromQueue(q.items[0].id)
            try expect(q.items.map(\.track.title) == ["Midnight City"], "remove")
            try await waitUntil("queue-Ereignis dekodiert") {
                rec.events.contains { if case .queue(let s) = $0 { return s.items.count == 1 } else { return false } }
            }
            q = try await api.clearQueue()
            try expect(q.items.isEmpty, "clear")
        }

        await step("Player-Befehle (pause/seek/volume/mode/next)") {
            _ = try await api.play(ref: "jellyfin:t1", when: .now)
            _ = try await api.play(ref: "jellyfin:t2", when: .end)
            try await waitUntil("playing") { try await api.state().state == .playing }
            var st = try await api.setVolume(37.4)
            try expect(st.volume == 37, "volume \(st.volume)")
            st = try await api.setMode(shuffle: true, repeatMode: .all)
            try expect(st.shuffle && st.repeatMode == .all, "mode")
            st = try await api.setMode(shuffle: false, repeatMode: .off, djMode: false)
            try expect(!st.shuffle && st.repeatMode == .off && !st.djMode, "mode zurueck")
            st = try await api.player("pause")
            try expect(st.state == .paused, "pause -> \(st.state)")
            _ = try await api.seek(1.25)
            try await waitUntil("position-Ereignis 1.25") {
                rec.events.contains { if case .position(let p) = $0 { return p.position == 1.25 } else { return false } }
            }
            _ = try await api.player("play")
            _ = try await api.player("next")
            try await waitUntil("Midnight City laeuft") {
                try await api.state().track?.title == "Midnight City"
            }
            st = try await api.player("stop")
            try expect(st.state == .stopped, "stop")
            _ = try await api.setVolume(100)
        }

        await step("Bibliothek (ListPayload<BrowseItem>, CollectionDetail)") {
            let artists = try await api.library("artists")
            try expect(artists.items.map(\.name) == ["Kavinsky"], "artists \(artists.items.map(\.name))")
            let albums = try await api.library("albums")
            try expect(albums.items.first?.id == "a1" && albums.items.first?.artworkRef == "jellyfin:a1",
                       "albums \(albums.items)")
            let album = try await api.album("a1")
            try expect(album.info?.name == "OutRun" && !album.tracks.isEmpty, "album")
            let pls = try await api.library("playlists")
            try expect(pls.items.first?.name == "Synthwave", "playlists")
            let pl = try await api.jellyfinPlaylist("p1")
            try expect(pl.tracks.map(\.title) == ["Nightcall", "Midnight City"], "playlist p1")
            let random = try await api.libraryTracks("random")
            try expect(random.items.count == 3, "random \(random.items.count)")
            do {
                _ = try await api.album("gibtsnicht")
                throw E2EFailure(description: "404 erwartet")
            } catch APIError.http(let status, _, let code) {
                try expect(status == 404 && code == "not_found", "APIError \(status) \(code)")
            }
        }

        await step("Lokale Playlists (Segment-Kodierung, LocalPlaylist)") {
            let name = "Fahrt nach Köln / 100% Nacht?"
            try await api.createPlaylist(name)
            try await api.addToPlaylist(name, ref: "jellyfin:t3")
            try await api.addToPlaylist(name, ref: "youtube:yt000000001")
            let all = try await api.playlists()
            try expect(all.items.contains { $0.name == name && $0.count == 2 }, "Liste \(all.items.map(\.name))")
            var pl = try await api.playlist(name)
            try expect(pl.tracks.map(\.ref) == ["jellyfin:t3", "youtube:yt000000001"], "tracks \(pl.tracks.map(\.ref))")
            try await api.removeFromPlaylist(name, ref: "youtube:yt000000001")
            pl = try await api.playlist(name)
            try expect(pl.count == 1, "nach remove \(pl.count)")
            try await api.deletePlaylist(name)
            do {
                _ = try await api.playlist(name)
                throw E2EFailure(description: "404 erwartet")
            } catch APIError.http(let status, let message, _) {
                try expect(status == 404 && !message.isEmpty, "404 \(status) \(message)")
            }
        }

        await step("YouTube-Download -> Cache (DownloadPayload, CacheListing)") {
            _ = try await api.play(ref: "youtube:yt000000002", when: .now)
            try await waitUntil("Sunset laeuft") { rec.trackTitles.contains("Sunset") }
            try expect(rec.events.contains { if case .download(let d) = $0 { return d.ref == "youtube:yt000000002" } else { return false } },
                       "kein download-Ereignis")
            _ = try await api.player("stop")
            let cache = try await api.cache()
            guard let e = cache.entries.first(where: { $0.ref == "youtube:yt000000002" }) else {
                throw E2EFailure(description: "nicht im Cache: \(cache.entries.map(\.ref))")
            }
            try expect(e.bytes > 0 && !e.pinned && e.lastUsed != nil, "CacheEntry \(e)")
            try expect(e.title == "Sunset" && e.track?.artist == "The Midnight", "CacheEntry-Track")
            try expect(cache.totalBytes >= e.bytes && cache.limitBytes != nil, "Summen")
            try await api.pin(e.ref, true)
            let pinned = try await api.cache().entries.first { $0.ref == e.ref }?.pinned
            try expect(pinned == true, "pin")
            try await api.deleteCached(e.ref)
            let rest = try await api.cache().entries
            try expect(rest.allSatisfy { $0.ref != e.ref }, "delete")
        }

        await step("Verlauf + Statistik (HistoryEntry, JSONValue)") {
            let hist = try await api.history(limit: 20)
            try expect(!hist.items.isEmpty, "Verlauf leer")
            try expect(hist.items.allSatisfy { !$0.track.ref.isEmpty && ($0.playedAt ?? 0) > 0 },
                       "HistoryEntry-Felder")
            let stats = try await api.stats()
            try expect((stats["total_plays"]?.intValue ?? 0) >= 1, "stats \(stats)")
            try expect(stats["top_artists"]?.arrayValue != nil, "top_artists")
        }

        await step("Frag DjQwen (AskResponse, dj_message)") {
            let r = try await api.ask("spiel Tech Noir")
            try expect(r.reply == "Alles klar, ist eingereiht!", "reply \(r.reply)")
            try expect(r.actions.first?["action"]?.stringValue == "play", "actions \(r.actions)")
            try await waitUntil("dj_message") {
                rec.events.contains { if case .djMessage(let m) = $0 { return m.role == "assistant" && !m.text.isEmpty } else { return false } }
            }
            try await waitUntil("Tech Noir laeuft") { rec.trackTitles.contains("Tech Noir") }
        }

        await step("Einstellungen (settings/patch, Fehler)") {
            let before = try await api.settings()
            try expect(before["moderation_every"]?.intValue != nil, "settings \(before)")
            let after = try await api.patchSettings(["crossfade_seconds": .number(3.5)])
            try expect(after["crossfade_seconds"]?.doubleValue == 3.5, "patch")
            _ = try await api.patchSettings(["crossfade_seconds": before["crossfade_seconds"] ?? .number(1)])
            do {
                _ = try await api.patchSettings(["gibtsnicht": .bool(true)])
                throw E2EFailure(description: "400 erwartet")
            } catch APIError.http(let status, _, let code) {
                try expect(status == 400 && code == "unknown_setting", "\(status) \(code)")
            }
        }

        await step("Alle Ereignisse dekodierbar (keine unknown)") {
            let unknown = rec.types.filter { $0.hasPrefix("unknown") }
            try expect(unknown.isEmpty, "unbekannte Ereignistypen \(unknown)")
            for t in ["state", "track", "queue", "position", "download", "dj_message"] {
                try expect(rec.types.contains(t), "kein \(t)-Ereignis gesehen (\(rec.types.sorted()))")
            }
        }

        stream.stop()
        _ = try? await api.player("stop")
        print("Ereignisse empfangen: \(rec.events.count), Typen: \(rec.types.sorted().joined(separator: ", "))")
        if failures > 0 {
            print("Swift-E2E: \(failures) Schritt(e) fehlgeschlagen")
            exit(1)
        }
        print("Swift-E2E: alle Schritte ok")
        exit(0)
    }
}
