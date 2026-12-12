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
        ScrollView {
            header
            if tracks.isEmpty {
                Text("Keine Titel")
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .center)
                    .padding(30)
            }
            LazyVStack(spacing: 0) {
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
            .padding(.horizontal, Theme.pageInset - 10)
            .padding(.bottom, 24)
        }
        .navigationTitle(title)
    }

    private var header: some View {
        HStack(alignment: .bottom, spacing: 24) {
            ArtworkView(ref: artworkRef, fallbackURL: artworkURL, size: 180, cornerRadius: 14,
                        symbol: "square.stack")
                .shadow(color: .black.opacity(0.4), radius: 22, y: 10)
            VStack(alignment: .leading, spacing: 8) {
                Text(title)
                    .display(46, weight: .medium)
                    .lineLimit(2)
                    .minimumScaleFactor(0.6)
                Text(subtitle)
                    .font(.system(size: 14))
                    .foregroundStyle(.secondary)
                Text("\(tracks.count) Titel · \(formatTime(tracks.reduce(0) { $0 + $1.duration }))")
                    .font(.system(size: 12))
                    .foregroundStyle(.tertiary)
                HStack(spacing: 10) {
                    Button { store.playAll(tracks) } label: {
                        Label("Queue ersetzen", systemImage: "play.fill")
                            .font(.system(size: 13, weight: .semibold))
                            .foregroundStyle(.white)
                            .padding(.horizontal, 18).padding(.vertical, 8)
                            .background(Capsule().fill(Theme.accent))
                    }
                    .buttonStyle(PressStyle())
                    ghostButton("Zufällig", "shuffle") { store.playAll(tracks, shuffled: true) }
                    Menu("Anstellen") {
                        Button("Als Nächstes") { store.enqueueAll(tracks, next: true) }
                        Button("Hinten anstellen") { store.enqueueAll(tracks) }
                    }.fixedSize()
                }
                .padding(.top, 4)
                .disabled(tracks.isEmpty)
            }
            Spacer()
        }
        .padding(.horizontal, Theme.pageInset)
        .padding(.top, Theme.topRoom + 6)
        .padding(.bottom, 18)
    }

    private func ghostButton(_ text: String, _ symbol: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(text, systemImage: symbol)
                .font(.system(size: 13, weight: .medium))
                .padding(.horizontal, 14).padding(.vertical, 8)
                .background(Capsule().fill(Color.primary.opacity(0.10)))
                .overlay(Capsule().strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
        }
        .buttonStyle(PressStyle())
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
                            .font(.system(size: 13, weight: .semibold))
                            .padding(.horizontal, 14).padding(.vertical, 7)
                            .background(Capsule().fill(Color.primary.opacity(0.10)))
                    }
                    .buttonStyle(PressStyle())
                }
                if store.localPlaylists.isEmpty {
                    ContentUnavailableView {
                        Label("Noch keine Playlists", systemImage: "star.square.on.square")
                    } description: {
                        Text("Lege eine an oder füge Titel per Rechtsklick → „Zu Playlist“ hinzu.")
                    } actions: {
                        Button("Neue Playlist") { NewPlaylistPrompt.run(store: store) }
                    }
                    .frame(maxHeight: .infinity)
                } else {
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(store.localPlaylists) { pl in
                                NavigationLink(value: LibraryRoute.localPlaylist(pl.name)) {
                                    HStack(spacing: 12) {
                                        Image(systemName: "music.note.list")
                                            .font(.system(size: 16))
                                            .foregroundStyle(Theme.accent)
                                            .frame(width: 44, height: 44)
                                            .background(Theme.accent.opacity(0.14),
                                                        in: RoundedRectangle(cornerRadius: 8, style: .continuous))
                                        Text(pl.name).font(.system(size: 14, weight: .medium))
                                        Spacer()
                                        Text("\(pl.count) Titel")
                                            .font(.system(size: 12))
                                            .foregroundStyle(.secondary)
                                    }
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 6)
                                    .rowHighlight()
                                }
                                .buttonStyle(.plain)
                                .contextMenu {
                                    Button(role: .destructive) { store.deletePlaylist(pl.name) } label: {
                                        Label("Playlist löschen", systemImage: "trash")
                                    }
                                }
                            }
                        }
                        .padding(.horizontal, Theme.pageInset - 10)
                        .padding(.bottom, 20)
                    }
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
