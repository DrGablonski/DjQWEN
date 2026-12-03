import SwiftUI

/// Durchgehende Player-Leiste unten im Hauptfenster.
struct PlayerBar: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        HStack(spacing: 18) {
            nowPlayingInfo
                .frame(minWidth: 200, idealWidth: 280, maxWidth: 340, alignment: .leading)
            VStack(spacing: 4) {
                TransportControls()
                ScrubberView()
            }
            .frame(minWidth: 280, maxWidth: 560)
            .frame(maxWidth: .infinity)
            rightControls
                .frame(minWidth: 220, idealWidth: 260, maxWidth: 320, alignment: .trailing)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .frame(height: 76)
        .background(.bar)
        .disabled(!store.isOnline)
    }

    private var nowPlayingInfo: some View {
        HStack(spacing: 10) {
            ArtworkView(track: store.track, size: 52)
                .onTapGesture { store.selection = .nowPlaying }
            VStack(alignment: .leading, spacing: 2) {
                if let t = store.track {
                    Text(t.title)
                        .font(.callout.weight(.semibold))
                        .lineLimit(1)
                    HStack(spacing: 6) {
                        SourceBadge(source: t.source)
                        Text(t.artist.isEmpty ? t.album : t.artist)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                } else {
                    Text(store.isOnline ? "Nichts läuft" : "Kern nicht verbunden")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Text(store.isOnline ? "Suche etwas oder schalte den DJ-Modus ein." : store.sidecar.statusText)
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                        .lineLimit(1)
                }
            }
            if store.playState == .loading {
                ProgressView().controlSize(.small)
            }
        }
    }

    private var rightControls: some View {
        HStack(spacing: 12) {
            Toggle(isOn: Binding(get: { store.djMode }, set: { store.setDJMode($0) })) {
                Label("DJ", systemImage: "music.mic")
            }
            .toggleStyle(.button)
            .tint(Theme.accent)
            .help("DJ-Modus: DjQwen wählt weiter und moderiert")
            VolumeControl()
            ConnectionIndicator()
        }
    }
}

struct TransportControls: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        HStack(spacing: 18) {
            Button { store.toggleShuffle() } label: {
                Image(systemName: "shuffle")
                    .foregroundStyle(store.shuffle ? Theme.accent : Color.secondary)
            }
            .help(store.shuffle ? "Zufall an" : "Zufall aus")

            Button { store.previous() } label: { Image(systemName: "backward.fill") }
                .help("Zurück (⌘←)")

            Button { store.togglePlay() } label: {
                Image(systemName: store.isPlaying ? "pause.circle.fill" : "play.circle.fill")
                    .font(.system(size: 30))
                    .foregroundStyle(Theme.accent)
            }
            .help("Wiedergabe/Pause (Leertaste)")

            Button { store.next() } label: { Image(systemName: "forward.fill") }
                .help("Weiter (⌘→)")

            Button { store.cycleRepeat() } label: {
                Image(systemName: store.repeatMode == .one ? "repeat.1" : "repeat")
                    .foregroundStyle(store.repeatMode == .off ? Color.secondary : Theme.accent)
            }
            .help(repeatHelp)
        }
        .buttonStyle(.plain)
        .font(.system(size: 15, weight: .semibold))
    }

    private var repeatHelp: String {
        switch store.repeatMode {
        case .off: return "Wiederholen aus"
        case .all: return "Alle wiederholen"
        case .one: return "Titel wiederholen"
        }
    }
}

/// Fortschritt mit Seek; Position wird zwischen den 1-Hz-Events interpoliert.
struct ScrubberView: View {
    @Environment(AppStore.self) private var store
    @State private var dragging = false
    @State private var dragValue: Double = 0

    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.25)) { context in
            let duration = max(store.duration, 0)
            let live = store.position(at: context.date)
            let shown = dragging ? dragValue : live
            HStack(spacing: 8) {
                Text(formatTime(shown))
                    .frame(width: 44, alignment: .trailing)
                Slider(
                    value: Binding<Double>(
                        get: { min(shown, max(duration, 1)) },
                        set: { newValue in
                            dragValue = newValue
                            dragging = true
                        }),
                    in: 0...max(duration, 1),
                    onEditingChanged: { editing in
                        if editing {
                            if !dragging { dragValue = live }   // Klickwert aus `set:` nicht ueberschreiben
                            dragging = true
                        } else {
                            dragging = false
                            store.seek(to: dragValue)
                        }
                    })
                    .controlSize(.small)
                    .tint(Theme.accent)
                    .disabled(duration <= 0)
                Text(duration > 0 ? formatTime(duration) : "–:––")
                    .frame(width: 44, alignment: .leading)
            }
            .font(.caption.monospacedDigit())
            .foregroundStyle(.secondary)
        }
    }
}

/// Lautstaerke 0–300 % (Kern-Limiter verhindert Clipping).
struct VolumeControl: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: symbol)
                .frame(width: 18)
                .foregroundStyle(.secondary)
            Slider(value: Binding<Double>(get: { store.volume }, set: { store.setVolume($0) }),
                   in: 0...300)
                .controlSize(.small)
                .frame(width: 100)
                .tint(store.volume > 100 ? Color.orange : Theme.accent)
            Text("\(Int(store.volume.rounded())) %")
                .font(.caption.monospacedDigit())
                .foregroundStyle(store.volume > 100 ? Color.orange : Color.secondary)
                .frame(width: 42, alignment: .trailing)
        }
        .help("Lautstärke (über 100 % verstärkt der Kern mit Limiter)")
    }

    private var symbol: String {
        switch store.volume {
        case ..<1: return "speaker.slash.fill"
        case ..<60: return "speaker.wave.1.fill"
        case ..<140: return "speaker.wave.2.fill"
        default: return "speaker.wave.3.fill"
        }
    }
}

/// Punkt: gruen = live verbunden, gelb = HTTP ok aber kein Ereignisstrom, rot = Kern weg.
struct ConnectionIndicator: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        Circle()
            .fill(color)
            .frame(width: 8, height: 8)
            .help(tooltip)
    }

    private var color: Color {
        if !store.isOnline {
            if case .failed = store.sidecar.status { return .red }
            return .gray
        }
        return store.liveConnected ? .green : .yellow
    }

    private var tooltip: String {
        if !store.isOnline { return store.sidecar.statusText }
        return store.liveConnected ? "Live verbunden" : "Verbunden, Ereignisstrom wird aufgebaut …"
    }
}
