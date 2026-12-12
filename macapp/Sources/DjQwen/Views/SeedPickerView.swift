import SwiftUI

/// Kleine Titelsuche mit Vorschlaegen (Favoriten) – fuer DJ-Start und Ersteinrichtung.
struct TrackSeedSearch: View {
    @Environment(AppStore.self) private var store
    let onPick: (Track) -> Void

    @State private var query = ""
    @State private var tracks: [Track] = []
    @State private var searched = ""
    @State private var searching = false
    @State private var error: String?
    @State private var task: Task<Void, Never>?
    @FocusState private var focused: Bool

    private var shown: [Track] {
        query.trimmingCharacters(in: .whitespaces).isEmpty ? Array(store.favorites.prefix(8)) : tracks
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                TextField("Titel oder Künstler …", text: $query)
                    .textFieldStyle(.roundedBorder)
                    .focused($focused)
                    .onSubmit { search() }
                Button("Suchen") { search() }
                    .disabled(query.trimmingCharacters(in: .whitespaces).isEmpty || !store.isOnline)
                if searching { ProgressView().controlSize(.small) }
            }
            if !store.isOnline {
                Label(store.sidecar.statusText, systemImage: "bolt.horizontal.circle")
                    .foregroundStyle(.secondary)
            } else if let error {
                SettingsNote(text: error, isError: true)
            }
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(shown) { track in
                        Button { onPick(track) } label: { TrackRow(track: track) }
                            .buttonStyle(.plain)
                    }
                    if shown.isEmpty {
                        Text(!searched.isEmpty && !query.isEmpty && !searching
                             ? "Keine Treffer für „\(searched)“."
                             : "Suche einen Titel, mit dem es losgehen soll.")
                            .foregroundStyle(.secondary)
                            .padding(.vertical, 24)
                    }
                }
            }
            .frame(minHeight: 180)
        }
        .onAppear { focused = true }
        .onDisappear { task?.cancel() }
    }

    private func search() {
        task?.cancel()
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty, let api = store.api else { return }
        searching = true
        error = nil
        task = Task {
            do {
                let r = try await api.search(q, limit: 10)
                guard !Task.isCancelled else { return }
                tracks = r.jellyfin + r.youtube + r.file
                searched = q
            } catch {
                guard !Task.isCancelled else { return }
                self.error = error.localizedDescription
            }
            searching = false
        }
    }
}

/// Blatt „Womit soll der DJ anfangen?“.
struct SeedPickerView: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Womit soll der DJ anfangen?").display(26)
            Text("Wähle einen Titel. Von dort aus legt DjQwen weiter auf.")
                .foregroundStyle(.secondary)
            TrackSeedSearch { track in
                DJStart.start(with: track, store: store)
                dismiss()
            }
            HStack {
                Spacer()
                Button("Abbrechen") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
        }
        .padding(22)
        .frame(width: 560, height: 480)
    }
}
