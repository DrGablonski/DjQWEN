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
                Rectangle().fill(LinearGradient(colors: [Theme.accent.opacity(0.45), Theme.accentSecondary.opacity(0.35)],
                                                startPoint: .topLeading, endPoint: .bottomTrailing))
                Image(systemName: symbol)
                    .font(.system(size: max(10, size * 0.34), weight: .medium))
                    .foregroundStyle(.white.opacity(0.7))
            }
        }
        .frame(width: size, height: size)
        .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
            .strokeBorder(.primary.opacity(0.10), lineWidth: 0.5))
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
            .font(.system(size: 9.5, weight: .bold))
            .padding(.horizontal, 6).padding(.vertical, 2)
            .foregroundStyle(color)
            .background(color.opacity(0.16), in: Capsule())
            .accessibilityLabel("Quelle \(source.label)")
    }

    private var color: Color {
        switch source {
        case .jellyfin: return Theme.jellyfin
        case .youtube: return Theme.youtube
        default: return .secondary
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

/// Eine Titelzeile fuer Listen (Suche, Alben, Playlists, Verlauf): Hover-Hintergrund,
/// Abspiel-Symbol statt Nummer beim Ueberfahren, laufender Titel in Akzentfarbe.
struct TrackRow: View {
    @Environment(AppStore.self) private var store
    let track: Track
    var showArtwork = true
    var index: Int?
    var trailing: String?
    @State private var hovering = false

    private var isCurrent: Bool { store.track?.ref == track.ref }

    var body: some View {
        HStack(spacing: 12) {
            if let index {
                ZStack {
                    if hovering {
                        Image(systemName: "play.fill")
                            .font(.system(size: 11))
                            .foregroundStyle(.primary)
                    } else if isCurrent && store.isPlaying {
                        Image(systemName: "waveform")
                            .font(.system(size: 11))
                            .foregroundStyle(Theme.accent)
                            .symbolEffect(.variableColor.iterative, options: .repeating)
                    } else {
                        Text("\(index)")
                            .font(.system(size: 12).monospacedDigit())
                            .foregroundStyle(isCurrent ? Theme.accent : Color.secondary)
                    }
                }
                .frame(width: 24)
            }
            if showArtwork {
                ArtworkView(track: track, size: 40, cornerRadius: 6)
                    .overlay {
                        if hovering && index == nil {
                            RoundedRectangle(cornerRadius: 6, style: .continuous).fill(.black.opacity(0.45))
                            Image(systemName: "play.fill").font(.system(size: 13)).foregroundStyle(.white)
                        }
                    }
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(track.title)
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(isCurrent ? Theme.accent : Color.primary)
                    .lineLimit(1)
                Text(subtitle)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            if let trailing {
                Text(trailing)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
            }
            SourceBadge(source: track.source)
            Text(track.duration > 0 ? formatTime(track.duration) : "")
                .font(.system(size: 12).monospacedDigit())
                .foregroundStyle(.secondary)
                .frame(width: 48, alignment: .trailing)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .rowHighlight(active: isCurrent && !hovering)
        .onHover { hovering = $0 }
    }

    private var subtitle: String {
        [track.artist, track.album].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

/// Kontextmenue „Jetzt / Als Nächstes / Hinten an / Zu Playlist“.
struct TrackMenuItems: View {
    @Environment(AppStore.self) private var store
    let track: Track
    var showPlay = true

    var body: some View {
        if showPlay {
            Button { store.play(track, when: .now) } label: { Label("Jetzt spielen", systemImage: "play.fill") }
        }
        Button { store.play(track, when: .next) } label: { Label("Als Nächstes", systemImage: "text.insert") }
        Button { store.play(track, when: .end) } label: { Label("Hinten anstellen", systemImage: "text.append") }
        let liked = store.favorites.contains { $0.ref == track.ref }
        Button {
            store.like(track)
        } label: {
            Label(liked ? "Aus Favoriten entfernen" : "Gefällt mir", systemImage: liked ? "heart.slash" : "heart")
        }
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
                    .tint(Theme.accent)
                Button("Log öffnen") { sidecar.openLog() }
                Button("Einstellungen …") { UIRouter.shared.settings(.paths, in: store) }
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
                    LoadingDots()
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

/// Drei huepfende Punkte als Ladeanzeige.
struct LoadingDots: View {
    @State private var phase = false

    var body: some View {
        HStack(spacing: 9) {
            ForEach(0..<3, id: \.self) { i in
                Circle()
                    .fill(Color.secondary)
                    .frame(width: 10, height: 10)
                    .offset(y: phase ? -6 : 3)
                    .animation(.easeInOut(duration: 0.5).repeatForever(autoreverses: true).delay(Double(i) * 0.15),
                               value: phase)
            }
        }
        .onAppear { phase = true }
    }
}

/// Toast-Einblendung oben im Fenster (Glas-Kapsel).
struct ToastView: View {
    let toast: Toast
    let dismiss: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: toast.isError ? "exclamationmark.triangle.fill" : "checkmark.circle.fill")
                .foregroundStyle(toast.isError ? Color.orange : Color.green)
            Text(toast.text)
                .font(.system(size: 13, weight: .medium))
                .lineLimit(2)
            Button(action: dismiss) {
                Image(systemName: "xmark").font(.system(size: 10, weight: .bold))
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().strokeBorder(.primary.opacity(0.12), lineWidth: 0.5))
        .shadow(color: .black.opacity(0.3), radius: 14, y: 6)
        .padding(.top, 12)
    }
}

/// Seitenueberschrift: grosse Serifenschrift, darunter eine kleine Zeile.
/// `topInset` Platz fuer die Ampel-Knoepfe (nur auf Seiten ohne Zurueck-Knopf noetig; der
/// Root legt ihn ohnehin als Sicherheitsabstand an).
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
        HStack(alignment: .lastTextBaseline, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title).display(44).lineLimit(1).minimumScaleFactor(0.6)
                if let subtitle {
                    Text(subtitle).font(.system(size: 12)).foregroundStyle(.secondary)
                }
            }
            Spacer()
            trailing()
        }
        .padding(.horizontal, Theme.pageInset)
        .padding(.top, Theme.topRoom)
        .padding(.bottom, 10)
    }
}

extension PageHeader where Trailing == EmptyView {
    init(_ title: String, subtitle: String? = nil) {
        self.init(title, subtitle: subtitle) { EmptyView() }
    }
}

/// Eingabefeld im Pillen-Stil (Suche, Filter, Chat).
struct PillField: View {
    let prompt: String
    @Binding var text: String
    var symbol: String?
    var font: Font = .system(size: 14)

    var body: some View {
        HStack(spacing: 8) {
            if let symbol { Image(systemName: symbol).foregroundStyle(.secondary) }
            TextField(prompt, text: $text)
                .textFieldStyle(.plain)
                .font(font)
            if !text.isEmpty {
                Button { text = "" } label: { Image(systemName: "xmark.circle.fill") }
                    .buttonStyle(.plain)
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        .background(.regularMaterial.opacity(0.7), in: Capsule())
        .overlay(Capsule().strokeBorder(.primary.opacity(0.10), lineWidth: 0.5))
    }
}

/// Kleine Abschnittsueberschrift (Serif) fuer Regale und Gruppen.
struct SectionTitle: View {
    let title: String
    var subtitle: String?

    init(_ title: String, subtitle: String? = nil) {
        self.title = title
        self.subtitle = subtitle
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title).display(26)
            if let subtitle {
                Text(subtitle).font(.system(size: 11)).foregroundStyle(.secondary)
            }
        }
    }
}
