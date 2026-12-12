import SwiftUI

/// Hauptfenster: Ambient-Hintergrund, Sidebar + Detail (NavigationStack) + Player-Leiste.
/// Die Titelleiste ist ausgeblendet (Inhalt laeuft bis oben), die Seitenleiste ist ein
/// eigenes, einklappbares Panel – so zieht sich der Hintergrund durch alle Bereiche.
struct RootView: View {
    @Environment(AppStore.self) private var store
    @AppStorage("ui.sidebarVisible") private var sidebarVisible = true
    @State private var path = NavigationPath()
    @State private var tint: Color?
    @AppStorage(UIRouter.onboardingDoneKey) private var onboardingDone = false

    var body: some View {
        @Bindable var router = UIRouter.shared
        ZStack {
            AmbientBackground(tint: tint, playing: store.isPlaying)

            VStack(spacing: 0) {
                HStack(spacing: 0) {
                    if sidebarVisible {
                        SidebarView(sidebarVisible: $sidebarVisible)
                            .frame(width: 224)
                            .transition(.move(edge: .leading).combined(with: .opacity))
                    }
                    content
                }
                PlayerBar()
            }
        }
        .frame(minWidth: 980, minHeight: 620)
        .background(WindowChrome())
        .animation(.smooth(duration: 0.3), value: sidebarVisible)
        .task(id: store.track?.ref ?? "") { await updateTint() }
        .sheet(item: $router.sheet) { sheet in
            Group {
                switch sheet {
                case .onboarding: OnboardingView()
                case .seed: SeedPickerView()
                }
            }
            .environment(store)
            .tint(Theme.accent)
        }
        .onAppear { showOnboardingIfNew() }
        .onChange(of: store.selection) { path = NavigationPath() }
        .onReceive(NotificationCenter.default.publisher(for: .toggleSidebar)) { _ in
            sidebarVisible.toggle()
        }
    }

    private var content: some View {
        NavigationStack(path: $path) {
            detail(for: store.selection ?? .nowPlaying)
                .id(store.selection)
                .transition(.opacity)
                .toolbar(.hidden, for: .windowToolbar)
                .navigationDestination(for: LibraryRoute.self) { route in
                    routeView(route)
                        .toolbar(.hidden, for: .windowToolbar)
                }
        }
        .animation(.easeOut(duration: 0.2), value: store.selection)
        .overlay(alignment: .topLeading) { floatingButtons }
        .overlay(alignment: .top) {
            if let toast = store.toast {
                ToastView(toast: toast) { store.dismissToast() }
                    .padding(.top, 6)
                    .transition(.move(edge: .top).combined(with: .opacity))
            }
        }
        .animation(.spring(duration: 0.3), value: store.toast)
    }

    /// Zurueck (bei gepushter Seite) und – bei eingeklappter Seitenleiste – deren Knopf.
    private var floatingButtons: some View {
        HStack(spacing: 8) {
            if !sidebarVisible {
                GlassCircleButton(symbol: "sidebar.left") { sidebarVisible = true }
                    .help("Seitenleiste einblenden (⌃⌘S)")
                    .transition(.scale.combined(with: .opacity))
            }
            if !path.isEmpty {
                GlassCircleButton(symbol: "chevron.left") {
                    if !path.isEmpty { path.removeLast() }
                }
                .help("Zurück")
                .transition(.scale.combined(with: .opacity))
            }
        }
        .padding(.leading, sidebarVisible ? 16 : 84)    // links neben den Ampel-Knoepfen
        .padding(.top, sidebarVisible ? 10 : 8)
        .animation(Theme.spring, value: path.count)
        .animation(Theme.spring, value: sidebarVisible)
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
        case .settings: SettingsView()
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

    /// Bereits eingerichtete Installationen nicht erneut fragen.
    private func showOnboardingIfNew() {
        guard !onboardingDone else { return }
        if !AppConfig.jellyfinURL.isEmpty || !AppConfig.llmProfiles.isEmpty {
            onboardingDone = true
        } else {
            UIRouter.shared.sheet = .onboarding
        }
    }

    /// Hintergrundfarbe aus dem Cover des laufenden Titels.
    private func updateTint() async {
        guard let t = store.track else { tint = nil; return }
        let cache = ArtworkCache.shared
        var img = cache.cached(ref: t.ref, size: 128)
        if img == nil {
            img = await cache.image(ref: t.ref, fallbackURL: t.artworkURL, size: 128, api: store.api)
        }
        guard !Task.isCancelled else { return }
        tint = img?.ambientColor()
    }
}

extension Notification.Name {
    static let toggleSidebar = Notification.Name("djqwen.toggleSidebar")
}

// MARK: - Sidebar

struct SidebarView: View {
    @Environment(AppStore.self) private var store
    @Binding var sidebarVisible: Bool

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("DjQwen").display(28, weight: .semibold)
                Spacer()
                Button { sidebarVisible = false } label: {
                    Image(systemName: "sidebar.left")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(.secondary)
                        .frame(width: 26, height: 26)
                        .contentShape(Rectangle())
                }
                .buttonStyle(PressStyle())
                .help("Seitenleiste ausblenden (⌃⌘S)")
            }
            .padding(.horizontal, 16)
            .padding(.top, 38)
            .padding(.bottom, 14)

            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    row(.nowPlaying)
                    row(.search)
                    row(.ask)

                    heading("Bibliothek")
                    row(.artists)
                    row(.albums)
                    row(.jellyfinPlaylists)
                    row(.recent)

                    heading("DjQwen")
                    row(.myPlaylists)
                    row(.history)
                    row(.cache)
                }
                .padding(.horizontal, 10)
            }
            .scrollIndicators(.never)

            VStack(spacing: 6) {
                SidebarStatus()
                row(.settings)
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 10)
        }
        .background(.black.opacity(0.18))
        .overlay(alignment: .trailing) {
            Rectangle().fill(.primary.opacity(0.06)).frame(width: 0.5)
        }
    }

    private func heading(_ text: String) -> some View {
        Text(text.uppercased())
            .font(.system(size: 10.5, weight: .semibold))
            .tracking(0.8)
            .foregroundStyle(.tertiary)
            .padding(.horizontal, 10)
            .padding(.top, 18)
            .padding(.bottom, 4)
    }

    private func row(_ item: SidebarItem) -> some View {
        SidebarRow(item: item, selected: store.selection == item) {
            store.selection = item
        } badge: {
            badge(for: item)
        }
    }

    @ViewBuilder
    private func badge(for item: SidebarItem) -> some View {
        switch item {
        case .nowPlaying:
            if store.isPlaying {
                Image(systemName: "waveform")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.accent)
                    .symbolEffect(.variableColor.iterative, options: .repeating)
            }
        case .cache:
            if !store.downloads.isEmpty {
                Text("\(store.downloads.count)")
                    .font(.system(size: 10, weight: .bold))
                    .padding(.horizontal, 6).padding(.vertical, 1)
                    .background(Theme.accent.opacity(0.25), in: Capsule())
            }
        case .myPlaylists:
            if !store.localPlaylists.isEmpty {
                Text("\(store.localPlaylists.count)")
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
            }
        default:
            EmptyView()
        }
    }
}

private struct SidebarRow<Badge: View>: View {
    let item: SidebarItem
    let selected: Bool
    let action: () -> Void
    @ViewBuilder var badge: () -> Badge
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: item.symbol)
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.accent)
                    .frame(width: 20)
                Text(item.title)
                    .font(.system(size: 13, weight: selected ? .semibold : .regular))
                    .lineLimit(1)
                Spacer(minLength: 4)
                badge()
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .fill(Color.primary.opacity(selected ? 0.12 : (hovering ? 0.06 : 0)))
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(scale: 0.985))
        .onHover { h in withAnimation(Theme.quick) { hovering = h } }
        .animation(Theme.quick, value: selected)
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
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
            if store.isOnline {
                HStack(spacing: 10) {
                    ForEach(store.health.entries) { entry in
                        HStack(spacing: 3) {
                            HealthDot(status: entry.status)
                            Text(shortName(entry.name))
                                .font(.system(size: 10))
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            } else if case .failed = store.sidecar.status {
                Button("Kern neu starten") { store.sidecar.retry() }
                    .controlSize(.small)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func shortName(_ s: String) -> String {
        s == "Stimme (TTS)" ? "TTS" : s
    }
}
