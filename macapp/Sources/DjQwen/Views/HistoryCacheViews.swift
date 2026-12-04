import SwiftUI

// MARK: - Verlauf & Statistik

struct HistoryStatsView: View {
    @Environment(AppStore.self) private var store

    struct Payload {
        var history: [HistoryEntry]
        var stats: JSONValue
    }

    var body: some View {
        LoadingView(id: "history", load: { (api: APIClient) async throws -> Payload in
            async let h = api.history(limit: 200)
            async let s = api.stats()
            return Payload(history: try await h.items, stats: (try? await s) ?? .null)
        }) { (data: Payload) in
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    PageHeader("Verlauf & Statistik")
                    StatsSection(stats: data.stats)
                        .padding(.horizontal, Theme.pageInset)
                    SectionTitle("Zuletzt gespielt")
                        .padding(.horizontal, Theme.pageInset)
                    if data.history.isEmpty {
                        Text("Noch nichts gespielt.")
                            .foregroundStyle(.secondary)
                            .padding(.horizontal, Theme.pageInset)
                    }
                    LazyVStack(spacing: 0) {
                        ForEach(Array(data.history.enumerated()), id: \.offset) { pair in
                            let entry = pair.element
                            TrackRow(track: entry.track, trailing: Self.relative(entry.playedAt))
                                .onTapGesture(count: 2) { store.play(entry.track, when: .now) }
                                .contextMenu { TrackMenuItems(track: entry.track) }
                        }
                    }
                    .padding(.horizontal, Theme.pageInset - 10)
                }
                .padding(.bottom, 24)
            }
        }
    }

    private static func relative(_ ts: Double?) -> String? {
        guard let ts, ts > 0 else { return nil }
        let f = RelativeDateTimeFormatter()
        f.locale = Locale(identifier: "de_DE")
        f.unitsStyle = .short
        return f.localizedString(for: Date(timeIntervalSince1970: ts), relativeTo: Date())
    }
}

/// Stellt `/stats` generisch dar: Zahlen als Kacheln, Listen von {name,count} als Ranglisten.
/// (Das Format ist in §4 nicht festgelegt – so bleibt die UI robust.)
struct StatsSection: View {
    let stats: JSONValue

    struct Tile: Identifiable {
        let id: String      // Beschriftung
        let value: String
    }

    struct RankRow: Identifiable {
        let id: Int
        let name: String
        let count: String
    }

    struct Ranking: Identifiable {
        let id: String      // Beschriftung
        let rows: [RankRow]
    }

    private var numbers: [Tile] {
        guard let o = stats.objectValue else { return [] }
        var out: [Tile] = []
        for key in o.keys.sorted() {
            guard let v = o[key] else { continue }
            switch v {
            case .number(let n):
                let text: String
                if key.contains("seconds") {
                    text = Self.hours(n)
                } else if key.contains("bytes") {
                    text = formatBytes(Int(n))
                } else {
                    text = n == n.rounded() ? String(Int(n)) : String(format: "%.1f", n)
                }
                out.append(Tile(id: Self.label(key), value: text))
            case .string(let str):
                out.append(Tile(id: Self.label(key), value: str))
            default:
                continue
            }
        }
        return out
    }

    private static func rankRow(_ item: JSONValue, index: Int) -> RankRow? {
        if let obj = item.objectValue {
            var name: String? = obj["name"]?.stringValue ?? obj["title"]?.stringValue ?? obj["artist"]?.stringValue
            if name == nil, let t = obj["track"]?.objectValue {
                let parts: [String] = [t["title"]?.stringValue, t["artist"]?.stringValue].compactMap { $0 }
                name = parts.joined(separator: " – ")
            }
            let count: String = obj["count"]?.stringValue ?? obj["plays"]?.stringValue ?? ""
            guard let name else { return nil }
            return RankRow(id: index, name: name, count: count)
        }
        if let pair = item.arrayValue, pair.count >= 2, let n = pair[0].stringValue {
            return RankRow(id: index, name: n, count: pair[1].stringValue ?? "")
        }
        if let str = item.stringValue {
            return RankRow(id: index, name: str, count: "")
        }
        return nil
    }

    private var rankings: [Ranking] {
        guard let o = stats.objectValue else { return [] }
        var out: [Ranking] = []
        for key in o.keys.sorted() {
            guard let arr = o[key]?.arrayValue, !arr.isEmpty else { continue }
            var rows: [RankRow] = []
            for (i, item) in arr.prefix(10).enumerated() {
                if let r = Self.rankRow(item, index: i) { rows.append(r) }
            }
            if !rows.isEmpty { out.append(Ranking(id: Self.label(key), rows: rows)) }
        }
        return out
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            if numbers.isEmpty && rankings.isEmpty {
                Text("Noch keine Statistik.")
                    .foregroundStyle(.secondary)
            }
            if !numbers.isEmpty {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12)], alignment: .leading, spacing: 12) {
                    ForEach(numbers) { item in
                        VStack(alignment: .leading, spacing: 4) {
                            Text(item.value)
                                .font(.system(size: 30, weight: .medium, design: .serif).monospacedDigit())
                                .foregroundStyle(Theme.accent)
                            Text(item.id)
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(14)
                        .glassSurface()
                    }
                }
            }
            if !rankings.isEmpty {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 260), spacing: 16, alignment: .top)],
                          alignment: .leading, spacing: 16) {
                    ForEach(rankings) { ranking in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(ranking.id).display(20)
                            ForEach(ranking.rows) { row in
                                HStack {
                                    Text("\(row.id + 1).")
                                        .foregroundStyle(.secondary)
                                        .frame(width: 22, alignment: .trailing)
                                    Text(row.name).lineLimit(1)
                                    Spacer()
                                    Text(row.count)
                                        .foregroundStyle(.secondary)
                                        .monospacedDigit()
                                }
                                .font(.callout)
                            }
                        }
                        .padding(14)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .glassSurface()
                    }
                }
            }
        }
    }

    private static let labels: [String: String] = [
        "total_plays": "Wiedergaben",
        "plays": "Wiedergaben",
        "total_seconds": "Hörzeit",
        "listened_seconds": "Hörzeit",
        "unique_tracks": "Verschiedene Titel",
        "unique_artists": "Verschiedene Künstler",
        "top_artists": "Top-Künstler",
        "top_tracks": "Top-Titel",
        "top_genres": "Top-Genres",
        "sources": "Quellen",
        "cache_bytes": "Cache-Größe",
    ]

    private static func label(_ key: String) -> String {
        if let l = labels[key] { return l }
        return key.replacingOccurrences(of: "_", with: " ").capitalized
    }

    private static func hours(_ seconds: Double) -> String {
        let h = seconds / 3600
        return h >= 1 ? String(format: "%.1f h", h) : "\(Int(seconds / 60)) min"
    }
}

// MARK: - Cache & Downloads

struct CacheView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        LoadingView(id: "cache", load: { api in try await api.cache() }) { (listing: CacheListing) in
            VStack(spacing: 0) {
                PageHeader("Cache & Downloads", subtitle: subtitle(listing)) {
                    Button { store.bumpRevision() } label: { Label("Aktualisieren", systemImage: "arrow.clockwise") }
                }
                if let limit = listing.limitBytes, limit > 0 {
                    ProgressView(value: min(1, Double(listing.totalBytes) / Double(limit)))
                        .tint(Double(listing.totalBytes) / Double(limit) > 0.9 ? Color.orange : Theme.accent)
                        .padding(.horizontal, Theme.pageInset)
                        .padding(.bottom, 8)
                }
                if !store.downloads.isEmpty {
                    downloadsSection
                }
                if listing.entries.isEmpty {
                    ContentUnavailableView("Cache ist leer", systemImage: "arrow.down.circle",
                                           description: Text("YouTube-Titel werden beim Abspielen hier dauerhaft gespeichert."))
                } else {
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(listing.entries) { entry in
                                CacheRow(entry: entry)
                            }
                        }
                        .padding(.horizontal, Theme.pageInset - 10)
                        .padding(.bottom, 20)
                    }
                }
            }
        }
    }

    private func subtitle(_ l: CacheListing) -> String {
        var s = "\(l.entries.count) Titel · \(formatBytes(l.totalBytes))"
        if let limit = l.limitBytes, limit > 0 { s += " von \(formatBytes(limit))" }
        return s
    }

    private var downloadsSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionTitle("Lädt gerade")
            ForEach(store.downloads.values.sorted { $0.ref < $1.ref }, id: \.ref) { dl in
                HStack {
                    Text(dl.ref).lineLimit(1).font(.callout)
                    ProgressView(value: dl.progress)
                        .tint(Theme.accent)
                    Text("\(Int(dl.progress * 100)) %")
                        .font(.caption.monospacedDigit())
                        .frame(width: 40, alignment: .trailing)
                }
            }
        }
        .padding(.horizontal, Theme.pageInset)
        .padding(.bottom, 10)
    }
}

private struct CacheRow: View {
    @Environment(AppStore.self) private var store
    let entry: CacheEntry

    var body: some View {
        HStack(spacing: 12) {
            ArtworkView(ref: entry.ref, fallbackURL: entry.track?.artworkURL ?? "", size: 40, cornerRadius: 6)
            VStack(alignment: .leading, spacing: 2) {
                Text(entry.title).lineLimit(1)
                Text(entry.artist).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            Text(formatBytes(entry.bytes))
                .font(.caption.monospacedDigit())
                .foregroundStyle(.secondary)
            Button {
                store.setPinned(entry.ref, !entry.pinned)
            } label: {
                Image(systemName: entry.pinned ? "pin.fill" : "pin")
                    .foregroundStyle(entry.pinned ? Theme.accent : Color.secondary)
            }
            .buttonStyle(.plain)
            .help(entry.pinned ? "Angeheftet – wird nie automatisch gelöscht" : "Anheften")
            Button {
                store.deleteCached(entry.ref)
            } label: {
                Image(systemName: "trash")
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .help("Aus dem Cache löschen")
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .rowHighlight()
        .contextMenu {
            if let t = entry.track { TrackMenuItems(track: t) }
            Button("Abspielen") { store.play(query: entry.ref, when: .now) }
        }
        .onTapGesture(count: 2) {
            if let t = entry.track { store.play(t, when: .now) }
        }
    }
}
