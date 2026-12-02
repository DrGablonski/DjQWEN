import SwiftUI

/// Hauptfenster: Sidebar + Detail (NavigationStack) + durchgehende Player-Leiste.
struct RootView: View {
    @Environment(AppStore.self) private var store
    @State private var columnVisibility: NavigationSplitViewVisibility = .all

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 0) {
            NavigationSplitView(columnVisibility: $columnVisibility) {
                SidebarView()
                    .navigationSplitViewColumnWidth(min: 190, ideal: 220, max: 280)
            } detail: {
                NavigationStack {
                    detail(for: store.selection ?? .nowPlaying)
                        .navigationDestination(for: LibraryRoute.self) { route in
                            routeView(route)
                        }
                }
                .id(store.selection)     // Seitenwechsel setzt den Stapel zurueck
            }
            .overlay(alignment: .top) {
                if let toast = store.toast {
                    ToastView(toast: toast) { store.dismissToast() }
                        .transition(.move(edge: .top).combined(with: .opacity))
                }
            }
            .animation(.spring(duration: 0.3), value: store.toast)
            Divider()
            PlayerBar()
        }
        .frame(minWidth: 960, minHeight: 600)
    }

    @ViewBuilder
    private func detail(for item: SidebarItem) -> some View {
        switch item {
        case .nowPlaying: NowPlayingView()
        case .search: SearchView()
        case .artists: ArtistsView()
        case .albums: AlbumsView()
        case .jellyfinPlaylists: JellyfinPlaylistsView()
        case .recent: RecentView()
        case .myPlaylists: MyPlaylistsView()
        case .history: HistoryStatsView()
        case .cache: CacheView()
        case .ask: AskView()
        }
    }

    @ViewBuilder
    private func routeView(_ route: LibraryRoute) -> some View {
        switch route {
        case .artist(let a): ArtistDetailView(artist: a)
        case .album(let a): AlbumDetailView(album: a)
        case .jellyfinPlaylist(let p): JellyfinPlaylistDetailView(playlist: p)
        case .localPlaylist(let name): LocalPlaylistDetailView(name: name)
        }
    }
}

struct SidebarView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        @Bindable var store = store
        List(selection: $store.selection) {
            Section {
                row(.nowPlaying)
                row(.search)
                row(.ask)
            }
            Section("Bibliothek") {
                row(.artists)
                row(.albums)
                row(.jellyfinPlaylists)
                row(.recent)
            }
            Section("DjQwen") {
                row(.myPlaylists)
                row(.history)
                row(.cache)
            }
        }
        .listStyle(.sidebar)
        .safeAreaInset(edge: .bottom) {
            SidebarStatus()
        }
    }

    private func row(_ item: SidebarItem) -> some View {
        Label {
            HStack {
                Text(item.title)
                Spacer()
                badge(for: item)
            }
        } icon: {
            Image(systemName: item.symbol)
        }
        .tag(item)
    }

    @ViewBuilder
    private func badge(for item: SidebarItem) -> some View {
        switch item {
        case .nowPlaying:
            if store.isPlaying {
                Image(systemName: "waveform")
                    .foregroundStyle(Theme.accent)
                    .symbolEffect(.variableColor.iterative, options: .repeating)
            }
        case .cache:
            if !store.downloads.isEmpty {
                Text("\(store.downloads.count)")
                    .font(.caption2.weight(.bold))
                    .padding(.horizontal, 5)
                    .background(Theme.accent.opacity(0.25), in: Capsule())
            }
        case .myPlaylists:
            if !store.localPlaylists.isEmpty {
                Text("\(store.localPlaylists.count)")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        default:
            EmptyView()
        }
    }
}

/// Unten in der Sidebar: Kern-/Dienststatus.
private struct SidebarStatus: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                ConnectionIndicator()
                Text(store.isOnline ? (store.liveConnected ? "Kern verbunden" : "Verbinde Ereignisse …")
                                    : store.sidecar.statusText)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
            if store.isOnline {
                HStack(spacing: 10) {
                    ForEach(store.health.entries) { entry in
                        HStack(spacing: 3) {
                            HealthDot(status: entry.status)
                            Text(shortName(entry.name))
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            } else if case .failed = store.sidecar.status {
                Button("Kern neu starten") { store.sidecar.retry() }
                    .controlSize(.small)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func shortName(_ s: String) -> String {
        s == "Stimme (TTS)" ? "TTS" : s
    }
}
