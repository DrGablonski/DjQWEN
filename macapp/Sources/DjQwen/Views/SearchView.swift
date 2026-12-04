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
                    .onSubmit { runSearch(immediately: true) }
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

            CoreGate { content }
                .padding(.horizontal, Theme.pageInset - 18)
        }
        .onAppear { fieldFocused = true }
        .onChange(of: store.searchFocusRequest) { fieldFocused = true }
        .onChange(of: store.searchText) { runSearch(immediately: false) }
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
        } else if !searching && lastQuery == query && results.jellyfin.isEmpty && results.youtube.isEmpty {
            ContentUnavailableView {
                Label("Keine Treffer für „\(query)“", systemImage: "questionmark.circle")
            } description: {
                Text("Versuch es anders – oder spiel die Anfrage direkt, DjQwen sucht dann selbst.")
            } actions: {
                Button("„\(query)“ jetzt spielen") { store.play(query: query, when: .now) }
            }
        } else {
            HStack(alignment: .top, spacing: 6) {
                ResultColumn(title: "Jellyfin", source: .jellyfin, tracks: results.jellyfin, loading: searching)
                ResultColumn(title: "YouTube", source: .youtube, tracks: results.youtube, loading: searching)
            }
        }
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
            guard !Task.isCancelled, let api = store.api else { return }
            searching = true
            defer { if !Task.isCancelled { searching = false } }
            do {
                let r = try await api.search(query)
                guard !Task.isCancelled else { return }
                results = r
                error = nil
                lastQuery = query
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
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(tracks) { track in
                            TrackRow(track: track)
                                .onTapGesture(count: 2) { store.play(track, when: .now) }
                                .contextMenu { TrackMenuItems(track: track) }
                        }
                    }
                    .padding(.bottom, 16)
                }
            }
        }
        .padding(.horizontal, 6)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
