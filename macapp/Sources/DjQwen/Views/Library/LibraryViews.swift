import SwiftUI

/// Navigationsziele innerhalb der Bibliothek (NavigationStack im Detailbereich).
enum LibraryRoute: Hashable {
    case artist(BrowseItem)
    case album(BrowseItem)
    case jellyfinPlaylist(BrowseItem)
    case localPlaylist(String)
}

/// Eintrag aus `/library/recent` bzw. `/random`: Titel ODER Album.
enum LibraryEntry: Decodable, Identifiable {
    case track(Track)
    case item(BrowseItem)

    var id: String {
        switch self {
        case .track(let t): return "t:" + t.ref
        case .item(let i): return "i:" + i.id
        }
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: AnyKey.self)
        let kind = c.string("type", "kind", "item_type").lowercased()
        if ["album", "musicalbum", "playlist", "artist", "musicartist"].contains(kind) {
            self = .item(try BrowseItem(from: decoder))
        } else if ["track", "audio", "song"].contains(kind) || c.string("ref").contains(":")
                    || c.double("duration") != nil {
            self = .track(try Track(from: decoder))
        } else {
            self = .item(try BrowseItem(from: decoder))
        }
    }
}

// MARK: - Kuenstler

/// Zeile fuer Kuenstler/Playlists: Cover, Name, Zaehler, Chevron bei Hover.
struct BrowseRow: View {
    let item: BrowseItem
    var symbol: String
    var circular = false
    var countLabel: String?
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 12) {
            ArtworkView(ref: item.artworkRef, fallbackURL: item.artworkURL, size: 44,
                        cornerRadius: circular ? 22 : 8, symbol: symbol)
            Text(item.name)
                .font(.system(size: 14, weight: .medium))
                .lineLimit(1)
            Spacer()
            if let countLabel {
                Text(countLabel).font(.system(size: 12)).foregroundStyle(.secondary)
            }
            Image(systemName: "chevron.right")
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(.tertiary)
                .opacity(hovering ? 1 : 0)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .rowHighlight()
        .onHover { hovering = $0 }
    }
}

struct ArtistsView: View {
    @State private var filter = ""

    var body: some View {
        PagedView(id: "artists", pageSize: 200, load: { api, limit, offset in
            try await api.library("artists", limit: limit, offset: offset).items
        }) { (page: PageState<BrowseItem>) in
            let shown = filter.isEmpty ? page.items
                : page.items.filter { $0.name.localizedCaseInsensitiveContains(filter) }
            VStack(spacing: 0) {
                PageHeader("Künstler", subtitle: "\(page.items.count)\(page.hasMore ? "+" : "") in Jellyfin") {
                    PillField(prompt: "Filtern", text: $filter, symbol: "line.3.horizontal.decrease")
                        .frame(width: 220)
                }
                if !filter.isEmpty && page.hasMore {
                    HStack {
                        Text("Der Filter sieht bisher nur \(page.items.count) geladene Künstler.")
                            .foregroundStyle(.secondary)
                        Button("Alle laden") { page.all() }.disabled(page.busy)
                    }
                    .font(.callout)
                    .padding(.bottom, 6)
                }
                if page.items.isEmpty {
                    ContentUnavailableView("Keine Künstler", systemImage: "music.mic",
                                           description: Text("Ist Jellyfin verbunden? Siehe Einstellungen."))
                        .frame(maxHeight: .infinity)
                } else {
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(shown) { artist in
                                NavigationLink(value: LibraryRoute.artist(artist)) {
                                    BrowseRow(item: artist, symbol: "music.mic", circular: true,
                                              countLabel: artist.trackCount.map { "\($0)" })
                                }
                                .buttonStyle(.plain)
                            }
                            PageFooter(state: page, automatic: filter.isEmpty)
                        }
                        .padding(.horizontal, Theme.pageInset - 10)
                        .padding(.bottom, 20)
                    }
                }
            }
        }
    }
}

struct ArtistDetailView: View {
    let artist: BrowseItem

    var body: some View {
        PagedView(id: "artist-\(artist.id)", load: { api, limit, offset in
            try await api.library("albums", limit: limit, offset: offset,
                                  extra: [URLQueryItem(name: "artist_id", value: artist.id)]).items
        }) { (page: PageState<BrowseItem>) in
            ScrollView {
                LazyVStack(spacing: 0) {
                    PageHeader(artist.name, subtitle: "\(page.items.count)\(page.hasMore ? "+" : "") Alben")
                    AlbumGrid(albums: page.items)
                        .padding(.horizontal, Theme.pageInset)
                    PageFooter(state: page)
                }
                .padding(.bottom, 24)
            }
        }
        .navigationTitle(artist.name)
    }
}

// MARK: - Alben

struct AlbumsView: View {
    var body: some View {
        PagedView(id: "albums", load: { api, limit, offset in
            try await api.library("albums", limit: limit, offset: offset).items
        }) { (page: PageState<BrowseItem>) in
            ScrollView {
                LazyVStack(spacing: 0) {
                    PageHeader("Alben", subtitle: "\(page.items.count)\(page.hasMore ? "+" : "") in Jellyfin")
                    if page.items.isEmpty {
                        ContentUnavailableView("Keine Alben", systemImage: "square.stack")
                    } else {
                        AlbumGrid(albums: page.items)
                            .padding(.horizontal, Theme.pageInset)
                        PageFooter(state: page)
                    }
                }
                .padding(.bottom, 24)
            }
        }
    }
}

/// Adaptives Raster: reflowt mit der Fensterbreite.
struct AlbumGrid: View {
    let albums: [BrowseItem]
    private let columns = [GridItem(.adaptive(minimum: 150, maximum: 210), spacing: 20, alignment: .top)]

    var body: some View {
        LazyVGrid(columns: columns, alignment: .leading, spacing: 24) {
            ForEach(albums) { album in
                NavigationLink(value: LibraryRoute.album(album)) {
                    AlbumCard(album: album)
                }
                .buttonStyle(PressStyle(scale: 0.98))
            }
        }
        .padding(.vertical, 6)
    }
}

/// Cover-Kachel: hebt sich bei Hover, Play-Knopf gleitet ein.
struct AlbumCard: View {
    @Environment(AppStore.self) private var store
    let album: BrowseItem
    @State private var hovering = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            GeometryReader { geo in
                ArtworkView(ref: album.artworkRef, fallbackURL: album.artworkURL, size: geo.size.width,
                            cornerRadius: 10, symbol: "square.stack")
                    .overlay(alignment: .bottomTrailing) {
                        Button(action: playAlbum) {
                            Image(systemName: "play.fill")
                                .font(.system(size: 14))
                                .foregroundStyle(.white)
                                .frame(width: 38, height: 38)
                                .background(Circle().fill(Theme.accent))
                                .shadow(color: .black.opacity(0.35), radius: 6, y: 3)
                        }
                        .buttonStyle(PressStyle(scale: 0.9))
                        .padding(10)
                        .opacity(hovering ? 1 : 0)
                        .offset(y: hovering ? 0 : 8)
                    }
            }
            .aspectRatio(1, contentMode: .fit)
            .hoverLift()

            VStack(alignment: .leading, spacing: 1) {
                Text(album.name)
                    .font(.system(size: 13, weight: .medium))
                    .lineLimit(1)
                Text([album.artist, album.year.map { String($0) } ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .animation(Theme.spring, value: hovering)
    }

    private func playAlbum() {
        guard let api = store.api else { return }
        let id = album.id
        Task {
            if let detail = try? await api.album(id), !detail.tracks.isEmpty {
                store.playAll(detail.tracks)
            }
        }
    }
}

// MARK: - Jellyfin-Playlists

struct JellyfinPlaylistsView: View {
    var body: some View {
        PagedView(id: "jf-playlists", load: { api, limit, offset in
            try await api.library("playlists", limit: limit, offset: offset).items
        }) { (page: PageState<BrowseItem>) in
            VStack(spacing: 0) {
                PageHeader("Playlists", subtitle: "aus Jellyfin")
                if page.items.isEmpty {
                    ContentUnavailableView("Keine Jellyfin-Playlists", systemImage: "music.note.list")
                        .frame(maxHeight: .infinity)
                } else {
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(page.items) { pl in
                                NavigationLink(value: LibraryRoute.jellyfinPlaylist(pl)) {
                                    BrowseRow(item: pl, symbol: "music.note.list",
                                              countLabel: pl.trackCount.map { "\($0) Titel" })
                                }
                                .buttonStyle(.plain)
                            }
                            PageFooter(state: page)
                        }
                        .padding(.horizontal, Theme.pageInset - 10)
                        .padding(.bottom, 20)
                    }
                }
            }
        }
    }
}

// MARK: - Zuletzt hinzugefuegt

struct RecentView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        PagedView(id: "recent", pageSize: 100, load: { api, limit, offset in
            try await api.get("/library/recent", query: [URLQueryItem(name: "limit", value: String(limit)),
                                                         URLQueryItem(name: "offset", value: String(offset))],
                              as: ListPayload<LibraryEntry>.self).items
        }) { (page: PageState<LibraryEntry>) in
            let albums: [BrowseItem] = page.items.compactMap { if case .item(let i) = $0 { return i } else { return nil } }
            let tracks: [Track] = page.items.compactMap { if case .track(let t) = $0 { return t } else { return nil } }
            ScrollView {
                LazyVStack(spacing: 0) {
                    PageHeader("Zuletzt hinzugefügt", subtitle: "neu in Jellyfin")
                    if page.items.isEmpty {
                        ContentUnavailableView("Nichts Neues", systemImage: "clock.badge")
                    }
                    if !albums.isEmpty {
                        AlbumGrid(albums: albums)
                            .padding(.horizontal, Theme.pageInset)
                    }
                    ForEach(tracks) { t in
                        TrackRow(track: t)
                            .onTapGesture(count: 2) { store.play(t, when: .now) }
                            .contextMenu { TrackMenuItems(track: t) }
                            .padding(.horizontal, Theme.pageInset - 10)
                    }
                    PageFooter(state: page)
                }
                .padding(.bottom, 20)
            }
        }
    }
}
