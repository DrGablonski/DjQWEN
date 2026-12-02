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

struct ArtistsView: View {
    @State private var filter = ""

    var body: some View {
        LoadingView(id: "artists", load: { api in try await api.library("artists", limit: 2000).items }) { (artists: [BrowseItem]) in
            let shown = filter.isEmpty ? artists
                : artists.filter { $0.name.localizedCaseInsensitiveContains(filter) }
            VStack(spacing: 0) {
                PageHeader("Künstler", subtitle: "\(artists.count) in Jellyfin") {
                    TextField("Filtern", text: $filter)
                        .textFieldStyle(.roundedBorder)
                        .frame(width: 200)
                }
                if artists.isEmpty {
                    ContentUnavailableView("Keine Künstler", systemImage: "music.mic",
                                           description: Text("Ist Jellyfin verbunden? Siehe Einstellungen."))
                } else {
                    List(shown) { artist in
                        NavigationLink(value: LibraryRoute.artist(artist)) {
                            HStack(spacing: 10) {
                                ArtworkView(ref: artist.artworkRef, fallbackURL: artist.artworkURL, size: 36,
                                            cornerRadius: 18, symbol: "music.mic")
                                Text(artist.name)
                                Spacer()
                                if let n = artist.trackCount {
                                    Text("\(n)").foregroundStyle(.secondary).font(.caption)
                                }
                            }
                        }
                    }
                    .listStyle(.inset)
                }
            }
        }
    }
}

struct ArtistDetailView: View {
    let artist: BrowseItem

    var body: some View {
        LoadingView(id: "artist-\(artist.id)", load: { api in
            try await api.library("albums", limit: 500,
                                  extra: [URLQueryItem(name: "artist_id", value: artist.id)]).items
        }) { (albums: [BrowseItem]) in
            ScrollView {
                PageHeader(artist.name, subtitle: "\(albums.count) Alben")
                AlbumGrid(albums: albums)
                    .padding(.horizontal, 24)
                    .padding(.bottom, 24)
            }
        }
        .navigationTitle(artist.name)
    }
}

// MARK: - Alben

struct AlbumsView: View {
    var body: some View {
        LoadingView(id: "albums", load: { api in try await api.library("albums", limit: 1000).items }) { (albums: [BrowseItem]) in
            ScrollView {
                PageHeader("Alben", subtitle: "\(albums.count) in Jellyfin")
                if albums.isEmpty {
                    ContentUnavailableView("Keine Alben", systemImage: "square.stack")
                } else {
                    AlbumGrid(albums: albums)
                        .padding(.horizontal, 24)
                        .padding(.bottom, 24)
                }
            }
        }
    }
}

struct AlbumGrid: View {
    let albums: [BrowseItem]
    private let columns = [GridItem(.adaptive(minimum: 150, maximum: 200), spacing: 18)]

    var body: some View {
        LazyVGrid(columns: columns, alignment: .leading, spacing: 20) {
            ForEach(albums) { album in
                NavigationLink(value: LibraryRoute.album(album)) {
                    AlbumCard(album: album)
                }
                .buttonStyle(.plain)
            }
        }
    }
}

struct AlbumCard: View {
    let album: BrowseItem
    @State private var hovering = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ArtworkView(ref: album.artworkRef, fallbackURL: album.artworkURL, size: 150,
                        cornerRadius: 10, symbol: "square.stack")
                .shadow(color: .black.opacity(hovering ? 0.35 : 0.15), radius: hovering ? 10 : 4, y: 3)
                .scaleEffect(hovering ? 1.03 : 1)
            Text(album.name)
                .font(.callout.weight(.medium))
                .lineLimit(1)
            Text([album.artist, album.year.map { String($0) } ?? ""].filter { !$0.isEmpty }.joined(separator: " · "))
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .frame(width: 150)
        .contentShape(Rectangle())
        .onHover { h in withAnimation(.easeOut(duration: 0.15)) { hovering = h } }
    }
}

// MARK: - Jellyfin-Playlists

struct JellyfinPlaylistsView: View {
    var body: some View {
        LoadingView(id: "jf-playlists", load: { api in try await api.library("playlists").items }) { (lists: [BrowseItem]) in
            VStack(spacing: 0) {
                PageHeader("Playlists", subtitle: "aus Jellyfin")
                if lists.isEmpty {
                    ContentUnavailableView("Keine Jellyfin-Playlists", systemImage: "music.note.list")
                } else {
                    List(lists) { pl in
                        NavigationLink(value: LibraryRoute.jellyfinPlaylist(pl)) {
                            HStack(spacing: 10) {
                                ArtworkView(ref: pl.artworkRef, fallbackURL: pl.artworkURL, size: 36,
                                            cornerRadius: 6, symbol: "music.note.list")
                                Text(pl.name)
                                Spacer()
                                if let n = pl.trackCount {
                                    Text("\(n) Titel").foregroundStyle(.secondary).font(.caption)
                                }
                            }
                        }
                    }
                    .listStyle(.inset)
                }
            }
        }
    }
}

// MARK: - Zuletzt hinzugefuegt

struct RecentView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        LoadingView(id: "recent", load: { api in
            try await api.get("/library/recent", query: [URLQueryItem(name: "limit", value: "100")],
                              as: ListPayload<LibraryEntry>.self).items
        }) { (entries: [LibraryEntry]) in
            let albums: [BrowseItem] = entries.compactMap { if case .item(let i) = $0 { return i } else { return nil } }
            let tracks: [Track] = entries.compactMap { if case .track(let t) = $0 { return t } else { return nil } }
            ScrollView {
                PageHeader("Zuletzt hinzugefügt", subtitle: "neu in Jellyfin")
                if entries.isEmpty {
                    ContentUnavailableView("Nichts Neues", systemImage: "clock.badge")
                }
                if !albums.isEmpty {
                    AlbumGrid(albums: albums)
                        .padding(.horizontal, 24)
                }
                if !tracks.isEmpty {
                    VStack(spacing: 0) {
                        ForEach(tracks) { t in
                            TrackRow(track: t)
                                .padding(.horizontal, 24)
                                .padding(.vertical, 3)
                                .onTapGesture(count: 2) { store.play(t, when: .now) }
                                .contextMenu { TrackMenuItems(track: t) }
                            Divider().padding(.leading, 24)
                        }
                    }
                }
            }
        }
    }
}
