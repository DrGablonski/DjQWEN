import SwiftUI

/// Startseite unterhalb der Buehne: Stimmungsradio, Favoriten, kuerzlich Gehoertes, Entdecken.
struct HomeSections: View {
    @Environment(AppStore.self) private var store
    @State private var recent: [Track] = []
    @State private var discover: [Track] = []
    @State private var recentError = false

    private static let moods: [(label: String, symbol: String, query: String)] = [
        ("Entspannt", "leaf", "entspannte ruhige Musik"),
        ("Fokus", "scope", "instrumentale Musik zum Konzentrieren"),
        ("Gute Laune", "sun.max", "fröhliche Musik für gute Laune"),
        ("Party", "party.popper", "tanzbare Party-Musik"),
        ("Spät abends", "moon.stars", "ruhige Musik für die Nacht"),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 22) {
            VStack(alignment: .leading, spacing: 8) {
                SectionTitle("Stimmungsradio")
                FlowLayout(spacing: 8) {
                    ForEach(Self.moods, id: \.label) { mood in
                        Button {
                            store.startRadio(mood.query)
                        } label: {
                            Label(mood.label, systemImage: mood.symbol)
                        }
                        .buttonStyle(SuggestionChipStyle())
                    }
                }
            }

            if store.favorites.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    SectionTitle("Favoriten")
                    Text("Noch keine. Drück beim laufenden Titel auf „Gefällt mir“.")
                        .foregroundStyle(.secondary)
                }
            } else {
                shelf("Favoriten", tracks: Array(store.favorites.prefix(20)))
            }

            if !recent.isEmpty {
                shelf("Kürzlich gehört", tracks: recent)
            } else if recentError {
                Text("Der Verlauf ließ sich nicht laden.").foregroundStyle(.secondary)
            }

            if !discover.isEmpty {
                shelf("Für dich", subtitle: "aus Jellyfin, passend zu deinen Hörgewohnheiten", tracks: discover)
            } else if store.health.jellyfin.ok != true {
                Button("Jellyfin für Empfehlungen verbinden …") {
                    UIRouter.shared.settings(.jellyfin, in: store)
                }
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
        .disabled(!store.isOnline)
        .task(id: "\(store.track?.ref ?? "")|\(store.dataRevision)|\(store.isOnline)") { await loadRecent() }
        .task(id: "\(store.dataRevision)|\(store.isOnline)|\(store.health.jellyfin.ok == true)") {
            await loadDiscover()
        }
    }

    private func shelf(_ title: String, subtitle: String? = nil, tracks: [Track]) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionTitle(title, subtitle: subtitle)
            ScrollView(.horizontal) {
                LazyHStack(alignment: .top, spacing: 14) {
                    ForEach(tracks) { TrackCard(track: $0) }
                }
                .padding(.vertical, 6)
            }
            .scrollIndicators(.never)
        }
    }

    private func loadRecent() async {
        guard let api = store.api else { return }
        do {
            var seen = Set<String>()
            let entries = try await api.history(limit: 40).items
            recent = Array(entries.map(\.track).filter { seen.insert($0.ref).inserted }.prefix(12))
            recentError = false
        } catch is CancellationError {
        } catch {
            recentError = true
        }
    }

    private func loadDiscover() async {
        guard let api = store.api else { return }
        guard store.health.jellyfin.ok == true else { discover = []; return }
        if let list = try? await api.libraryTracks("recommended", limit: 12) {
            var seen = Set<String>()
            discover = list.items.filter { seen.insert($0.ref).inserted }
        }
    }
}

/// Cover-Kachel: Klick spielt sofort, Rechtsklick wie ueberall.
private struct TrackCard: View {
    @Environment(AppStore.self) private var store
    let track: Track

    var body: some View {
        Button { store.play(track, when: .now) } label: {
            VStack(alignment: .leading, spacing: 5) {
                ArtworkView(track: track, size: 112, cornerRadius: 10)
                    .hoverLift()
                Text(track.title).font(.system(size: 12, weight: .medium)).lineLimit(1)
                Text(track.artist).font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(1)
            }
            .frame(width: 112, alignment: .leading)
        }
        .buttonStyle(PressStyle(scale: 0.98))
        .help("Jetzt spielen: \(track.displayLine)")
        .accessibilityLabel("\(track.displayLine) spielen")
        .contextMenu { TrackMenuItems(track: track) }
    }
}
