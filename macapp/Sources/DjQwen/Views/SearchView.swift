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
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Titel, Künstler, Album – oder YouTube-Link", text: $store.searchText)
                    .textFieldStyle(.plain)
                    .font(.title3)
                    .focused($fieldFocused)
                    .onSubmit { runSearch(immediately: true) }
                if searching { ProgressView().controlSize(.small) }
                if !store.searchText.isEmpty {
                    Button { store.searchText = "" } label: { Image(systemName: "xmark.circle.fill") }
                        .buttonStyle(.plain)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(12)
            .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .padding(.horizontal, 20)
            .padding(.top, 16)
            .padding(.bottom, 8)

            CoreGate { content }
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
            HStack(alignment: .top, spacing: 0) {
                ResultColumn(title: "Jellyfin", source: .jellyfin, tracks: results.jellyfin, loading: searching)
                Divider()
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
                SourceBadge(source: source)
                Text(title).font(.headline)
                Text("\(tracks.count)").foregroundStyle(.secondary)
                Spacer()
                if tracks.count > 1 {
                    Button("Alle hinten anstellen") { store.enqueueAll(tracks) }
                        .buttonStyle(.borderless)
                        .font(.caption)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)
            if tracks.isEmpty {
                Text(loading ? "Suche …" : "Keine Treffer")
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                List(tracks) { track in
                    TrackRow(track: track)
                        .onTapGesture(count: 2) { store.play(track, when: .now) }
                        .contextMenu { TrackMenuItems(track: track) }
                }
                .listStyle(.inset)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
