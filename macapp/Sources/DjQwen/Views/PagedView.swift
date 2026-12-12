import SwiftUI

/// Stand einer seitenweise geladenen Liste, wie ihn der Inhalt sieht.
struct PageState<Item> {
    let items: [Item]
    let hasMore: Bool
    let busy: Bool
    let error: String?
    let more: () -> Void
    let all: () -> Void
}

/// Wie LoadingView, aber seitenweise (limit/offset). Doppelte IDs werden verworfen,
/// damit `ForEach` stabil bleibt, falls sich die Bibliothek beim Blaettern aendert.
struct PagedView<Item: Identifiable, Content: View>: View {
    @Environment(AppStore.self) private var store
    let id: String
    var pageSize = 150
    let load: (APIClient, Int, Int) async throws -> [Item]
    @ViewBuilder let content: (PageState<Item>) -> Content

    @State private var items: [Item] = []
    @State private var offset = 0
    @State private var hasMore = false
    @State private var loaded = false
    @State private var busy = false
    @State private var error: String?
    @State private var generation = 0

    var body: some View {
        CoreGate {
            Group {
                if loaded {
                    content(PageState(items: items, hasMore: hasMore, busy: busy, error: error,
                                      more: { Task { await next() } },
                                      all: { Task { while await next() {} } }))
                } else if let error {
                    ContentUnavailableView {
                        Label("Laden fehlgeschlagen", systemImage: "exclamationmark.triangle")
                    } description: {
                        Text(error)
                    } actions: {
                        Button("Erneut versuchen") { Task { await reload() } }
                    }
                } else {
                    LoadingDots().frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .task(id: "\(id)|\(store.dataRevision)|\(store.isOnline)") { await reload() }
        }
    }

    private func unique(_ list: [Item]) -> [Item] {
        var seen = Set<Item.ID>()
        return list.filter { seen.insert($0.id).inserted }
    }

    private func reload() async {
        guard let api = store.api else { return }
        generation += 1
        let gen = generation
        busy = true
        // Schon Geblaettertes behalten (der Kern erlaubt hoechstens 1000 je Abruf).
        let count = max(pageSize, min(offset, 1000))
        do {
            let page = try await load(api, count, 0)
            guard gen == generation else { return }
            items = unique(page)
            offset = page.count
            hasMore = page.count >= count
            loaded = true
            error = nil
        } catch is CancellationError {
        } catch {
            guard gen == generation else { return }
            self.error = error.localizedDescription
        }
        if gen == generation { busy = false }
    }

    /// true = es kamen neue Eintraege.
    @discardableResult
    private func next() async -> Bool {
        guard let api = store.api, hasMore, !busy else { return false }
        let gen = generation
        busy = true
        do {
            let page = try await load(api, pageSize, offset)
            guard gen == generation else { return false }
            let before = items.count
            items = unique(items + page)
            offset += page.count
            hasMore = page.count >= pageSize && items.count > before
            error = nil
            busy = false
            return items.count > before
        } catch {
            guard gen == generation else { return false }
            if !(error is CancellationError) { self.error = error.localizedDescription }
            busy = false
            return false
        }
    }
}

/// Listenende: laedt beim Sichtbarwerden nach, mit Knopf als Rueckfall.
struct PageFooter<Item>: View {
    let state: PageState<Item>
    var automatic = true

    var body: some View {
        if state.hasMore {
            VStack(spacing: 6) {
                if let error = state.error { SettingsNote(text: error, isError: true) }
                if state.busy {
                    ProgressView().controlSize(.small)
                } else {
                    Button("Mehr laden") { state.more() }
                }
            }
            .frame(maxWidth: .infinity)
            .padding(14)
            .onAppear { if automatic && state.error == nil { state.more() } }
        }
    }
}
