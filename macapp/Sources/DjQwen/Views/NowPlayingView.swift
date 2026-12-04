import SwiftUI

/// „Jetzt läuft“: links Buehne (Baer oder grosses Cover) + Titelinfos,
/// rechts die Queue mit Drag&Drop.
struct NowPlayingView: View {
    @Environment(AppStore.self) private var store
    @AppStorage(AppConfig.Key.showBaer) private var showBaer = true

    var body: some View {
        CoreGate {
            HStack(spacing: 18) {
                stage
                    .frame(minWidth: 340, maxWidth: .infinity)
                QueueView()
                    .frame(minWidth: 300, idealWidth: 350, maxWidth: 420)
                    .glassSurface(radius: Theme.panelRadius, fill: 0.05)
            }
            .padding(.horizontal, 22)
            .padding(.top, Theme.topRoom - 8)
            .padding(.bottom, 18)
        }
    }

    private var stage: some View {
        VStack(spacing: 22) {
            Spacer(minLength: 0)
            Group {
                if showBaer {
                    BaerStageView()
                        .aspectRatio(4.0 / 3.0, contentMode: .fit)
                        .clipShape(RoundedRectangle(cornerRadius: Theme.panelRadius + 4, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: Theme.panelRadius + 4, style: .continuous)
                            .strokeBorder(.primary.opacity(0.10), lineWidth: 0.5))
                        .shadow(color: .black.opacity(0.4), radius: 28, y: 14)
                } else {
                    ArtworkView(track: store.track, size: 380, cornerRadius: Theme.panelRadius)
                        .shadow(color: .black.opacity(0.45), radius: 30, y: 16)
                        .overlay(alignment: .bottom) {
                            if store.dj.speaking, !store.dj.text.isEmpty {
                                DJCaption(text: store.dj.text).padding(12)
                            }
                        }
                }
            }
            .frame(maxWidth: 640, maxHeight: 470)

            trackInfo
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 6)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .overlay(alignment: .topTrailing) {
            CapsulePicker(items: [(true, "Bär"), (false, "Cover")], selection: $showBaer)
                .help("Bär-Bühne oder großes Cover")
        }
    }

    @ViewBuilder
    private var trackInfo: some View {
        if let t = store.track {
            VStack(spacing: 6) {
                Text(t.title)
                    .display(32, weight: .medium)
                    .multilineTextAlignment(.center)
                    .lineLimit(2)
                Text([t.artist, t.album].filter { !$0.isEmpty }.joined(separator: " — "))
                    .font(.system(size: 15))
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
                    .display(32, weight: .medium)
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
                    .tint(Theme.accent)
                }
            }
        }
    }
}

/// Warteschlange: Ziehen zum Sortieren, Entfernen per Knopf/Kontextmenue.
struct QueueView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Als Nächstes")
                    .display(22)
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
            .padding(.horizontal, 16)
            .padding(.top, 14)
            .padding(.bottom, 8)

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
                .listStyle(.plain)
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
        .rowHighlight()
        .onHover { hovering = $0 }
    }
}
