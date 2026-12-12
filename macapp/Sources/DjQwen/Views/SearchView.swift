import SwiftUI

/// Suche: ein Feld, getrennte Ergebnislisten Jellyfin / YouTube.
struct SearchView: View {
    @Environment(AppStore.self) private var store
    @FocusState private var fieldFocused: Bool

    @State private var results = SearchResults()
    @State private var searching = false
    @State private var error: String?
    @State private var lastQuery = ""
    @State private var searchTask: Task<Void, Never>?
    @State private var selected: String?

    private var flat: [Track] { results.file + results.jellyfin + results.youtube }

    private var selectedTrack: Track? {
        guard lastQuery == store.searchText.trimmingCharacters(in: .whitespacesAndNewlines) else { return nil }
        return flat.first { $0.ref == selected }
    }

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 0) {
            Text("Suche").display(44)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, Theme.pageInset)
                .padding(.top, Theme.topRoom)
                .padding(.bottom, 10)

            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Titel, Künstler, Album – oder YouTube-Link", text: $store.searchText)
                    .textFieldStyle(.plain)
                    .font(.system(size: 16))
                    .focused($fieldFocused)
                    .onSubmit {
                        if let t = selectedTrack { store.play(t, when: .now) } else { runSearch(immediately: true) }
                    }
                    .onKeyPress(.downArrow) { moveSelection(1) }
                    .onKeyPress(.upArrow) { moveSelection(-1) }
                    .onKeyPress(.escape) {
                        guard !store.searchText.isEmpty else { return .ignored }
                        store.searchText = ""
                        return .handled
                    }
                if searching { ProgressView().controlSize(.small) }
                if !store.searchText.isEmpty {
                    Button { store.searchText = "" } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 18)
            .padding(.vertical, 11)
            .background(.regularMaterial.opacity(0.7), in: Capsule())
            .overlay(Capsule().strokeBorder(fieldFocused ? Theme.accent.opacity(0.7) : Color.primary.opacity(0.10),
                                            lineWidth: fieldFocused ? 1.5 : 0.5))
            .animation(Theme.quick, value: fieldFocused)
            .padding(.horizontal, Theme.pageInset)
            .padding(.bottom, 12)

            if let t = selectedTrack {
                HStack(spacing: 12) {
                    Text("↩ spielen · ↑↓ wählen").foregroundStyle(.secondary)
                    Button("Als Nächstes (⌘↩)") { store.play(t, when: .next) }
                        .buttonStyle(.borderless)
                        .keyboardShortcut(.return, modifiers: .command)
                    Spacer()
                }
                .font(.caption)
                .padding(.horizontal, Theme.pageInset + 12)
                .padding(.bottom, 6)
            }

            if !results.failedSources.isEmpty && !searching && !store.searchText.isEmpty {
                HStack {
                    Label("Suche fehlgeschlagen bei " + results.failedSources.joined(separator: ", "),
                          systemImage: "exclamationmark.triangle")
                    Button("Erneut versuchen") { runSearch(immediately: true) }
                }.foregroundStyle(.secondary)
            }
            CoreGate { content }
                .padding(.horizontal, Theme.pageInset - 18)
        }
        .onDisappear { searchTask?.cancel() }
        .onAppear {
            fieldFocused = true
            restore()
        }
        .onChange(of: store.liveConnected) { _, connected in
            if connected { runSearch(immediately: true) }
        }
        .onChange(of: store.isOnline) { _, online in
            if online { runSearch(immediately: true) }
        }
        .onChange(of: store.searchFocusRequest) { fieldFocused = true }
        .onChange(of: store.searchText) {
            selected = nil
            runSearch(immediately: false)
        }
        .onDisappear { searchTask?.cancel() }
    }

    @ViewBuilder
    private var content: some View {
        let query = store.searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        if query.isEmpty {
            ContentUnavailableView("Was möchtest du hören?", systemImage: "magnifyingglass",
                                   description: Text("Jellyfin zuerst, YouTube als Ergänzung. Doppelklick spielt sofort."))
        } else if let error {
            ContentUnavailableView {
                Label("Suche fehlgeschlagen", systemImage: "exclamationmark.triangle")
            } description: {
                Text(error)
            } actions: {
                Button("Erneut") { runSearch(immediately: true) }
            }
        } else if !searching && lastQuery == query && flat.isEmpty {
            ContentUnavailableView {
                Label("Keine Treffer für „\(query)“", systemImage: "questionmark.circle")
            } description: {
                Text("Versuch es anders – oder spiel die Anfrage direkt, DjQwen sucht dann selbst.")
            } actions: {
                Button("„\(query)“ jetzt spielen") { store.play(query: query, when: .now) }
            }
        } else {
            HStack(alignment: .top, spacing: 6) {
                if !results.file.isEmpty {
                    ResultColumn(title: "Dateien", source: .file, tracks: results.file,
                                 loading: searching, selected: selected)
                }
                ResultColumn(title: "Jellyfin", source: .jellyfin, tracks: results.jellyfin,
                             loading: searching, selected: selected)
                ResultColumn(title: "YouTube", source: .youtube, tracks: results.youtube,
                             loading: searching, selected: selected)
            }
        }
    }

    /// Nach einem Seitenwechsel die letzten Treffer zeigen; sonst neu suchen.
    private func restore() {
        let query = store.searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else { return }
        if let last = UIRouter.shared.lastSearch, last.query == query {
            results = last.results
            lastQuery = query
        } else {
            runSearch(immediately: true)
        }
    }

    private func moveSelection(_ delta: Int) -> KeyPress.Result {
        let list = flat
        guard !list.isEmpty else { return .ignored }
        let i = list.firstIndex { $0.ref == selected }.map { $0 + delta } ?? (delta > 0 ? 0 : list.count - 1)
        selected = list[min(max(i, 0), list.count - 1)].ref
        return .handled
    }

    private func runSearch(immediately: Bool) {
        searchTask?.cancel()
        let query = store.searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !query.isEmpty else {
            results = SearchResults()
            error = nil
            searching = false
            lastQuery = ""
            return
        }
        searchTask = Task {
            if !immediately {
                try? await Task.sleep(for: .milliseconds(350))   // Entprellen beim Tippen
            }
            guard !Task.isCancelled else { return }
            guard let api = store.api else {
                searching = false
                return
            }
            searching = true
            defer { if !Task.isCancelled { searching = false } }
            do {
                let r = try await api.search(query)
                guard !Task.isCancelled else { return }
                results = r
                error = nil
                lastQuery = query
                UIRouter.shared.lastSearch = (query, r)
            } catch is CancellationError {
                return
            } catch {
                guard !Task.isCancelled else { return }
                self.error = error.localizedDescription
                lastQuery = query
            }
        }
    }
}

private struct ResultColumn: View {
    @Environment(AppStore.self) private var store
    let title: String
    let source: SourceKind
    let tracks: [Track]
    let loading: Bool
    let selected: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                Text(title).display(24)
                SourceBadge(source: source)
                Text("\(tracks.count)").font(.system(size: 12)).foregroundStyle(.secondary)
                Spacer()
                if tracks.count > 1 {
                    Button { store.enqueueAll(tracks) } label: {
                        Label("Alle anstellen", systemImage: "text.append")
                            .font(.system(size: 11.5, weight: .medium))
                            .padding(.horizontal, 10).padding(.vertical, 5)
                            .background(Capsule().fill(Color.primary.opacity(0.09)))
                    }
                    .buttonStyle(PressStyle())
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            if tracks.isEmpty {
                Text(loading ? "Suche …" : "Keine Treffer")
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(tracks) { track in
                                TrackRow(track: track)
                                    .overlay(alignment: .leading) {
                                        Button { store.play(track, when: .now) } label: {
                                            Color.clear.frame(width: 40, height: 40).contentShape(Rectangle())
                                        }
                                        .buttonStyle(.plain)
                                        .accessibilityLabel("Jetzt spielen: " + track.displayLine)
                                        .help("Jetzt spielen")
                                    }
                                    .background(RoundedRectangle(cornerRadius: 10, style: .continuous)
                                        .fill(Color.accentColor.opacity(track.ref == selected ? 0.25 : 0)))
                                    .accessibilityAddTraits(track.ref == selected ? .isSelected : [])
                                    .onTapGesture(count: 2) { store.play(track, when: .now) }
                                    .contextMenu { TrackMenuItems(track: track) }
                                    .id(track.ref)
                            }
                        }
                        .padding(.bottom, 16)
                    }
                    .onChange(of: selected) { _, ref in
                        if let ref, tracks.contains(where: { $0.ref == ref }) { proxy.scrollTo(ref) }
                    }
                }
            }
        }
        .padding(.horizontal, 6)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
