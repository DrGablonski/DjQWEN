import SwiftUI

/// Gemeinsame Detailansicht fuer Album / Playlist: Kopf mit Cover + Aktionen, Titelliste.
struct TrackCollectionView: View {
    @Environment(AppStore.self) private var store
    let title: String
    let subtitle: String
    let artworkRef: String
    let artworkURL: String
    let tracks: [Track]
    var showArtworkPerTrack = false
    /// Optional: Titel aus der Sammlung entfernen (lokale Playlists).
    var onRemove: ((Track) -> Void)?

    var body: some View {
        List {
            header
                .listRowSeparator(.hidden)
                .padding(.bottom, 8)
            if tracks.isEmpty {
                Text("Keine Titel")
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .center)
                    .padding(30)
            }
            ForEach(Array(tracks.enumerated()), id: \.offset) { pair in
                let track = pair.element
                TrackRow(track: track, showArtwork: showArtworkPerTrack, index: pair.offset + 1)
                    .onTapGesture(count: 2) { store.play(track, when: .now) }
                    .contextMenu {
                        TrackMenuItems(track: track)
                        if let onRemove {
                            Divider()
                            Button(role: .destructive) { onRemove(track) } label: {
                                Label("Aus Playlist entfernen", systemImage: "minus.circle")
                            }
                        }
                    }
            }
        }
        .listStyle(.inset)
        .navigationTitle(title)
    }

    private var header: some View {
        HStack(alignment: .bottom, spacing: 20) {
            ArtworkView(ref: artworkRef, fallbackURL: artworkURL, size: 170, cornerRadius: 12,
                        symbol: "square.stack")
                .shadow(color: .black.opacity(0.3), radius: 14, y: 6)
            VStack(alignment: .leading, spacing: 8) {
                Text(title)
                    .font(.largeTitle.weight(.bold))
                    .lineLimit(2)
                Text(subtitle)
                    .foregroundStyle(.secondary)
                Text("\(tracks.count) Titel · \(formatTime(tracks.reduce(0) { $0 + $1.duration }))")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
                HStack {
                    Button { store.playAll(tracks) } label: { Label("Abspielen", systemImage: "play.fill") }
                        .buttonStyle(.borderedProminent)
                    Button { store.playAll(tracks, shuffled: true) } label: {
                        Label("Zufällig", systemImage: "shuffle")
                    }
                    Button { store.enqueueAll(tracks) } label: {
                        Label("Hinten anstellen", systemImage: "text.append")
                    }
                }
                .disabled(tracks.isEmpty)
            }
            Spacer()
        }
        .padding(.top, 12)
    }
}

struct AlbumDetailView: View {
    let album: BrowseItem

    var body: some View {
        LoadingView(id: "album-\(album.id)", load: { api in try await api.album(album.id) }) { (detail: CollectionDetail) in
            let info = detail.info ?? album
            TrackCollectionView(
                title: info.name,
                subtitle: [info.artist, info.year.map { String($0) } ?? ""].filter { !$0.isEmpty }.joined(separator: " · "),
                artworkRef: album.artworkRef,
                artworkURL: info.artworkURL.isEmpty ? album.artworkURL : info.artworkURL,
                tracks: detail.tracks)
        }
    }
}

struct JellyfinPlaylistDetailView: View {
    let playlist: BrowseItem

    var body: some View {
        LoadingView(id: "jfpl-\(playlist.id)", load: { api in try await api.jellyfinPlaylist(playlist.id) }) { (detail: CollectionDetail) in
            TrackCollectionView(
                title: playlist.name,
                subtitle: "Jellyfin-Playlist",
                artworkRef: playlist.artworkRef,
                artworkURL: playlist.artworkURL,
                tracks: detail.tracks,
                showArtworkPerTrack: true)
        }
    }
}

// MARK: - Lokale Playlists

struct MyPlaylistsView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        CoreGate {
            VStack(spacing: 0) {
                PageHeader("Meine Playlists", subtitle: "lokal in DjQwen") {
                    Button {
                        NewPlaylistPrompt.run(store: store)
                    } label: {
                        Label("Neue Playlist", systemImage: "plus")
                    }
                }
                if store.localPlaylists.isEmpty {
                    ContentUnavailableView {
                        Label("Noch keine Playlists", systemImage: "star.square.on.square")
                    } description: {
                        Text("Lege eine an oder füge Titel per Rechtsklick → „Zu Playlist“ hinzu.")
                    } actions: {
                        Button("Neue Playlist") { NewPlaylistPrompt.run(store: store) }
                    }
                } else {
                    List(store.localPlaylists) { pl in
                        NavigationLink(value: LibraryRoute.localPlaylist(pl.name)) {
                            HStack {
                                Image(systemName: "music.note.list")
                                    .foregroundStyle(Theme.accent)
                                    .frame(width: 28)
                                Text(pl.name)
                                Spacer()
                                Text("\(pl.count) Titel")
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .contextMenu {
                            Button(role: .destructive) { store.deletePlaylist(pl.name) } label: {
                                Label("Playlist löschen", systemImage: "trash")
                            }
                        }
                    }
                    .listStyle(.inset)
                }
            }
        }
        .onAppear { store.refreshPlaylists() }
    }
}

struct LocalPlaylistDetailView: View {
    @Environment(AppStore.self) private var store
    let name: String

    var body: some View {
        LoadingView(id: "pl-\(name)", load: { api in try await api.playlist(name) }) { (pl: LocalPlaylist) in
            TrackCollectionView(
                title: pl.name.isEmpty ? name : pl.name,
                subtitle: "DjQwen-Playlist",
                artworkRef: pl.tracks.first?.ref ?? "",
                artworkURL: pl.tracks.first?.artworkURL ?? "",
                tracks: pl.tracks,
                showArtworkPerTrack: true,
                onRemove: { track in store.removeFromPlaylist(name, track: track) })
        }
    }
}
