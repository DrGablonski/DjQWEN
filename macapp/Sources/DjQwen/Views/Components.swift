import AppKit
import SwiftUI

// MARK: - Cover

/// Cover ueber den ArtworkCache (Kern-Proxy `/artwork/{ref}`), sonst Platzhalter.
struct ArtworkView: View {
    @Environment(AppStore.self) private var store
    let ref: String
    var fallbackURL: String = ""
    var size: CGFloat = 48
    var cornerRadius: CGFloat = Theme.coverRadius
    var symbol: String = "music.note"

    @State private var image: NSImage?

    init(track: Track?, size: CGFloat = 48, cornerRadius: CGFloat = Theme.coverRadius) {
        self.ref = track?.ref ?? ""
        self.fallbackURL = track?.artworkURL ?? ""
        self.size = size
        self.cornerRadius = cornerRadius
    }

    init(ref: String, fallbackURL: String, size: CGFloat, cornerRadius: CGFloat = Theme.coverRadius,
         symbol: String = "music.note") {
        self.ref = ref
        self.fallbackURL = fallbackURL
        self.size = size
        self.cornerRadius = cornerRadius
        self.symbol = symbol
    }

    private var pixelSize: Int {
        // Retina + etwas Reserve, auf feste Stufen gerundet (Cache-Treffer).
        let px = Int(size * 2)
        if px <= 128 { return 128 }
        if px <= 300 { return 300 }
        return 600
    }

    var body: some View {
        ZStack {
            if let image {
                Image(nsImage: image)
                    .resizable()
                    .interpolation(.high)
                    .scaledToFill()
            } else {
                Rectangle().fill(Theme.accentGradient).opacity(0.35)
                Image(systemName: symbol)
                    .font(.system(size: max(10, size * 0.38), weight: .semibold))
                    .foregroundStyle(.white.opacity(0.85))
            }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
            .strokeBorder(.primary.opacity(0.08), lineWidth: 1))
        .task(id: "\(ref)|\(pixelSize)|\(store.isOnline)") {
            image = ArtworkCache.shared.cached(ref: ref, size: pixelSize)
            guard image == nil else { return }
            image = await ArtworkCache.shared.image(ref: ref, fallbackURL: fallbackURL,
                                                    size: pixelSize, api: store.api)
        }
    }
}

// MARK: - Badges

struct SourceBadge: View {
    let source: SourceKind

    var body: some View {
        Text(source.label)
            .font(.caption2.weight(.bold))
            .padding(.horizontal, 6).padding(.vertical, 2)
            .foregroundStyle(.white)
            .background(color, in: Capsule())
            .accessibilityLabel("Quelle \(source.label)")
    }

    private var color: Color {
        switch source {
        case .jellyfin: return Theme.jellyfin
        case .youtube: return Theme.youtube
        default: return .gray
        }
    }
}

struct HealthDot: View {
    let status: HealthStatus

    var body: some View {
        Circle()
            .fill(color)
            .frame(width: 8, height: 8)
            .help(status.detail.isEmpty ? label : status.detail)
    }

    private var color: Color {
        switch status.ok {
        case .some(true): return .green
        case .some(false): return .red
        case .none: return .gray
        }
    }

    private var label: String {
        switch status.ok {
        case .some(true): return "ok"
        case .some(false): return "Fehler"
        case .none: return "unbekannt"
        }
    }
}

// MARK: - Titelzeile + Kontextmenue

/// Eine Titelzeile fuer Listen (Suche, Alben, Playlists, Verlauf).
struct TrackRow: View {
    let track: Track
    var showArtwork = true
    var index: Int?
    var trailing: String?

    var body: some View {
        HStack(spacing: 10) {
            if let index {
                Text("\(index)")
                    .font(.callout.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .frame(width: 24, alignment: .trailing)
            }
            if showArtwork {
                ArtworkView(track: track, size: 36, cornerRadius: 5)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(track.title)
                    .lineLimit(1)
                Text(subtitle)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            if let trailing {
                Text(trailing)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            SourceBadge(source: track.source)
            Text(track.duration > 0 ? formatTime(track.duration) : "")
                .font(.callout.monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(width: 48, alignment: .trailing)
        }
        .padding(.vertical, 2)
        .contentShape(Rectangle())
    }

    private var subtitle: String {
        [track.artist, track.album].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

/// Kontextmenue „Jetzt / Als Nächstes / Hinten an / Zu Playlist“.
struct TrackMenuItems: View {
    @Environment(AppStore.self) private var store
    let track: Track

    var body: some View {
        Button { store.play(track, when: .now) } label: { Label("Jetzt spielen", systemImage: "play.fill") }
        Button { store.play(track, when: .next) } label: { Label("Als Nächstes", systemImage: "text.insert") }
        Button { store.play(track, when: .end) } label: { Label("Hinten anstellen", systemImage: "text.append") }
        Divider()
        Menu {
            if store.localPlaylists.isEmpty {
                Text("Noch keine Playlists")
            }
            ForEach(store.localPlaylists) { pl in
                Button(pl.name) { store.addToPlaylist(track, playlist: pl.name) }
            }
            Divider()
            Button("Neue Playlist mit diesem Titel …") { NewPlaylistPrompt.run(store: store, track: track) }
        } label: {
            Label("Zu Playlist", systemImage: "text.badge.plus")
        }
        Divider()
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(track.ref, forType: .string)
        } label: {
            Label("Referenz kopieren", systemImage: "doc.on.doc")
        }
    }
}

/// Einfache modale Namensabfrage (NSAlert mit Textfeld) – funktioniert auch
/// aus Kontextmenues heraus, wo SwiftUI-Sheets keinen Anker haben.
@MainActor
enum NewPlaylistPrompt {
    static func run(store: AppStore, track: Track? = nil) {
        let alert = NSAlert()
        alert.messageText = "Neue Playlist"
        alert.informativeText = "Name der Playlist:"
        alert.addButton(withTitle: "Anlegen")
        alert.addButton(withTitle: "Abbrechen")
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 260, height: 24))
        field.placeholderString = "z. B. Sommerabend"
        alert.accessoryView = field
        alert.window.initialFirstResponder = field
        if alert.runModal() == .alertFirstButtonReturn {
            store.createPlaylist(field.stringValue, adding: track)
        }
    }
}

// MARK: - Zustaende

/// Zeigt den Inhalt nur, wenn der Kern erreichbar ist; sonst einen klaren Hinweis.
struct CoreGate<Content: View>: View {
    @Environment(AppStore.self) private var store
    @ViewBuilder let content: () -> Content

    var body: some View {
        if store.isOnline {
            content()
        } else {
            CoreUnavailableView()
        }
    }
}

struct CoreUnavailableView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let sidecar = store.sidecar
        ContentUnavailableView {
            switch sidecar.status {
            case .starting, .idle:
                Label {
                    Text("DjQwen-Kern startet …")
                } icon: {
                    ProgressView().controlSize(.large)
                }
            default:
                Label("Kern nicht erreichbar", systemImage: "bolt.horizontal.circle")
            }
        } description: {
            Text(sidecar.statusText)
        } actions: {
            HStack {
                Button("Erneut versuchen") { sidecar.retry() }
                    .buttonStyle(.borderedProminent)
                Button("Log öffnen") { sidecar.openLog() }
                SettingsLink { Text("Einstellungen …") }
            }
        }
    }
}

/// Generischer Lade-Container: laden / Fehler (mit Wiederholen) / Inhalt.
struct LoadingView<Value, Content: View>: View {
    @Environment(AppStore.self) private var store
    let id: String
    let load: (APIClient) async throws -> Value
    let content: (Value) -> Content

    @State private var value: Value?
    @State private var error: String?
    @State private var loading = false

    init(id: String, load: @escaping (APIClient) async throws -> Value,
         @ViewBuilder content: @escaping (Value) -> Content) {
        self.id = id
        self.load = load
        self.content = content
    }

    var body: some View {
        CoreGate {
            Group {
                if let value {
                    content(value)
                } else if let error {
                    ContentUnavailableView {
                        Label("Laden fehlgeschlagen", systemImage: "exclamationmark.triangle")
                    } description: {
                        Text(error)
                    } actions: {
                        Button("Erneut versuchen") { Task { await reload() } }
                    }
                } else {
                    ProgressView("Lade …")
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .task(id: "\(id)|\(store.dataRevision)|\(store.isOnline)") { await reload() }
        }
    }

    private func reload() async {
        guard let api = store.api else { return }
        loading = true
        defer { loading = false }
        do {
            let v = try await load(api)
            value = v
            error = nil
        } catch is CancellationError {
            // View verschwunden
        } catch {
            if value == nil { self.error = error.localizedDescription } else { store.report(error) }
        }
    }
}

/// Toast-Einblendung oben im Fenster.
struct ToastView: View {
    let toast: Toast
    let dismiss: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: toast.isError ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                .foregroundStyle(toast.isError ? Color.orange : Color.green)
            Text(toast.text)
                .font(.callout)
                .lineLimit(2)
            Button(action: dismiss) {
                Image(systemName: "xmark").font(.caption.weight(.bold))
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 14).padding(.vertical, 9)
        .background(.regularMaterial, in: Capsule())
        .shadow(color: .black.opacity(0.25), radius: 10, y: 4)
        .padding(.top, 10)
    }
}

/// Ueberschrift fuer Detailseiten.
struct PageHeader<Trailing: View>: View {
    let title: String
    var subtitle: String?
    @ViewBuilder var trailing: () -> Trailing

    init(_ title: String, subtitle: String? = nil, @ViewBuilder trailing: @escaping () -> Trailing) {
        self.title = title
        self.subtitle = subtitle
        self.trailing = trailing
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.largeTitle.weight(.bold))
                if let subtitle {
                    Text(subtitle).foregroundStyle(.secondary)
                }
            }
            Spacer()
            trailing()
        }
        .padding(.horizontal, 24)
        .padding(.top, 18)
        .padding(.bottom, 8)
    }
}

extension PageHeader where Trailing == EmptyView {
    init(_ title: String, subtitle: String? = nil) {
        self.init(title, subtitle: subtitle) { EmptyView() }
    }
}
