import SwiftUI

/// „Jetzt läuft“: links Buehne (Baer oder grosses Cover) + Titelinfos,
/// rechts die Queue mit Drag&Drop.
struct NowPlayingView: View {
    @Environment(AppStore.self) private var store
    @AppStorage(AppConfig.Key.showBaer) private var showBaer = true

    var body: some View {
        CoreGate {
            HStack(spacing: 0) {
                stage
                    .frame(minWidth: 340, maxWidth: .infinity)
                Divider()
                QueueView()
                    .frame(minWidth: 300, idealWidth: 360, maxWidth: 440)
            }
        }
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Picker("Bühne", selection: $showBaer) {
                    Label("Bär", systemImage: "pawprint").tag(true)
                    Label("Cover", systemImage: "photo").tag(false)
                }
                .pickerStyle(.segmented)
                .help("Bär-Bühne oder großes Cover")
            }
        }
    }

    private var stage: some View {
        VStack(spacing: 18) {
            Group {
                if showBaer {
                    BaerStageView()
                        .aspectRatio(4.0 / 3.0, contentMode: .fit)
                } else {
                    ArtworkView(track: store.track, size: 380, cornerRadius: Theme.cardRadius)
                        .shadow(color: .black.opacity(0.35), radius: 24, y: 12)
                        .overlay(alignment: .bottom) {
                            if store.dj.speaking, !store.dj.text.isEmpty {
                                DJCaption(text: store.dj.text).padding(12)
                            }
                        }
                }
            }
            .frame(maxWidth: 640, maxHeight: 460)

            trackInfo
            Spacer(minLength: 0)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(backgroundGlow)
    }

    @ViewBuilder
    private var trackInfo: some View {
        if let t = store.track {
            VStack(spacing: 6) {
                Text(t.title)
                    .font(.title.weight(.bold))
                    .multilineTextAlignment(.center)
                    .lineLimit(2)
                Text([t.artist, t.album].filter { !$0.isEmpty }.joined(separator: " — "))
                    .font(.title3)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                HStack(spacing: 8) {
                    SourceBadge(source: t.source)
                    if let y = t.year { Text(String(y)).foregroundStyle(.secondary) }
                    if store.bpm > 0 {
                        Text("\(Int(store.bpm.rounded())) BPM").foregroundStyle(.secondary)
                    }
                    if store.djMode {
                        Label("DJ-Modus", systemImage: "music.mic")
                            .foregroundStyle(Theme.accent)
                    }
                }
                .font(.caption.weight(.medium))
                if showBaer, store.dj.speaking, !store.dj.text.isEmpty {
                    // Untertitel steht schon auf der Buehne – hier nur Hinweis.
                    Label("DjQwen spricht …", systemImage: "waveform")
                        .font(.caption)
                        .foregroundStyle(Theme.accent)
                }
            }
        } else {
            VStack(spacing: 10) {
                Text("Bereit für Musik")
                    .font(.title2.weight(.semibold))
                Text("Suche einen Titel (⌘F), stöbere in der Bibliothek oder lass den DJ übernehmen.")
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                HStack {
                    Button("Suchen") { store.focusSearch() }
                    Button("DJ-Modus starten") {
                        store.setDJMode(true)
                        store.play()
                    }
                    .buttonStyle(.borderedProminent)
                }
            }
        }
    }

    private var backgroundGlow: some View {
        RadialGradient(colors: [Theme.accent.opacity(store.isPlaying ? 0.16 : 0.06), .clear],
                       center: .top, startRadius: 10, endRadius: 520)
            .animation(.easeInOut(duration: 0.6), value: store.isPlaying)
    }
}

/// Warteschlange: Ziehen zum Sortieren, Entfernen per Knopf/Kontextmenue.
struct QueueView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Als Nächstes")
                    .font(.headline)
                Spacer()
                if store.djMode {
                    Label("DJ füllt nach", systemImage: "sparkles")
                        .font(.caption)
                        .foregroundStyle(Theme.accent)
                }
                Button("Leeren") { store.clearQueue() }
                    .buttonStyle(.borderless)
                    .disabled(store.queue.items.isEmpty)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)

            if store.queue.items.isEmpty {
                ContentUnavailableView {
                    Label("Queue ist leer", systemImage: "list.bullet")
                } description: {
                    Text(store.djMode
                         ? "Der DJ sucht gleich passende Titel aus."
                         : "Füge Titel über die Suche hinzu oder aktiviere den DJ-Modus.")
                }
                .frame(maxHeight: .infinity)
            } else {
                List {
                    ForEach(store.queue.items) { item in
                        QueueRow(item: item)
                            .contextMenu {
                                Button {
                                    store.play(item.track, when: .now)
                                } label: { Label("Jetzt spielen", systemImage: "play.fill") }
                                Button(role: .destructive) {
                                    store.removeFromQueue(item)
                                } label: { Label("Aus Queue entfernen", systemImage: "minus.circle") }
                            }
                    }
                    .onMove { source, destination in
                        store.moveQueue(from: source, to: destination)
                    }
                }
                .listStyle(.inset)
                .scrollContentBackground(.hidden)
            }
            if store.queue.historyLen > 0 {
                Text("\(store.queue.historyLen) Titel im Verlauf")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
                    .padding(8)
            }
        }
    }
}

struct QueueRow: View {
    @Environment(AppStore.self) private var store
    let item: QueueItem
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "line.3.horizontal")
                .foregroundStyle(.tertiary)
            ArtworkView(track: item.track, size: 34, cornerRadius: 5)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.track.title).lineLimit(1)
                HStack(spacing: 4) {
                    if let origin = item.originLabel {
                        Text(origin)
                            .font(.caption2.weight(.bold))
                            .foregroundStyle(Theme.accent)
                    }
                    Text(item.track.artist)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 4)
            if let dl = store.downloads[item.track.ref] {
                ProgressView(value: dl.progress)
                    .progressViewStyle(.circular)
                    .controlSize(.mini)
                    .help("Wird geladen: \(Int(dl.progress * 100)) %")
            }
            if hovering {
                Button {
                    store.removeFromQueue(item)
                } label: {
                    Image(systemName: "xmark.circle.fill")
                }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .help("Entfernen")
            } else {
                Text(item.track.duration > 0 ? formatTime(item.track.duration) : "")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 2)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
    }
}
