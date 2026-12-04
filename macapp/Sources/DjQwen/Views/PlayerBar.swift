import SwiftUI

/// Schlanker Regler: Kapsel-Spur, Fuellung in Akzentfarbe, Knopf erscheint bei Hover/Ziehen.
/// `onChange` feuert waehrend des Ziehens, `onCommit` beim Loslassen.
struct AuraSlider: View {
    var value: Double
    var range: ClosedRange<Double>
    var tint: Color = .primary
    var height: CGFloat = 4
    var onChange: (Double) -> Void
    var onCommit: (() -> Void)?
    var disabled = false

    @State private var hovering = false
    @State private var dragging = false

    var body: some View {
        GeometryReader { geo in
            let span = max(range.upperBound - range.lowerBound, 0.0001)
            let frac = CGFloat(min(max((value - range.lowerBound) / span, 0), 1))
            let big = hovering || dragging
            ZStack(alignment: .leading) {
                Capsule().fill(Color.primary.opacity(0.16)).frame(height: height)
                Capsule().fill(big ? tint : tint.opacity(0.85))
                    .frame(width: max(0, geo.size.width * frac), height: height)
                Circle().fill(Color.white)
                    .frame(width: 11, height: 11)
                    .shadow(color: .black.opacity(0.35), radius: 2, y: 1)
                    .offset(x: max(0, min(geo.size.width - 11, geo.size.width * frac - 5.5)))
                    .opacity(big && !disabled ? 1 : 0)
            }
            .frame(maxHeight: .infinity)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0)
                .onChanged { g in
                    guard !disabled else { return }
                    dragging = true
                    let f = min(max(g.location.x / max(geo.size.width, 1), 0), 1)
                    onChange(range.lowerBound + Double(f) * span)
                }
                .onEnded { _ in
                    guard !disabled else { return }
                    dragging = false
                    onCommit?()
                })
            .onHover { hovering = $0 }
            .animation(Theme.quick, value: big)
        }
        .frame(height: 16)
        .opacity(disabled ? 0.4 : 1)
    }
}

/// Durchgehende Player-Leiste unten im Hauptfenster: Glas-Streifen mit drei Spalten.
struct PlayerBar: View {
    @Environment(AppStore.self) private var store
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 20) {
            nowPlayingInfo
                .frame(minWidth: 220, idealWidth: 300, maxWidth: 340, alignment: .leading)
            VStack(spacing: 5) {
                TransportControls()
                ScrubberView()
            }
            .frame(minWidth: 300, maxWidth: 580)
            .frame(maxWidth: .infinity)
            rightControls
                .frame(minWidth: 240, idealWidth: 280, maxWidth: 320, alignment: .trailing)
        }
        .padding(.horizontal, 20)
        .frame(height: 88)
        .background(scheme == .dark ? Color.black.opacity(0.35) : Color.white.opacity(0.45))
        .background(.ultraThinMaterial)
        .overlay(alignment: .top) {
            Rectangle().fill(.primary.opacity(0.07)).frame(height: 0.5)
        }
        .disabled(!store.isOnline)
    }

    private var nowPlayingInfo: some View {
        HStack(spacing: 12) {
            Button { store.selection = .nowPlaying } label: {
                ArtworkView(track: store.track, size: 56, cornerRadius: 8)
                    .shadow(color: .black.opacity(0.4), radius: 6, y: 2)
            }
            .buttonStyle(PressStyle())
            .help("Jetzt läuft")
            VStack(alignment: .leading, spacing: 3) {
                if let t = store.track {
                    Text(t.title)
                        .font(.system(size: 13, weight: .semibold))
                        .lineLimit(1)
                    HStack(spacing: 6) {
                        SourceBadge(source: t.source)
                        Text(t.artist.isEmpty ? t.album : t.artist)
                            .font(.system(size: 12))
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                    }
                } else {
                    Text(store.isOnline ? "Nichts läuft" : "Kern nicht verbunden")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(.secondary)
                    Text(store.isOnline ? "Suche etwas oder schalte den DJ-Modus ein." : store.sidecar.statusText)
                        .font(.system(size: 11))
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
        HStack(spacing: 14) {
            DJToggle()
            VolumeControl()
            ConnectionIndicator()
        }
    }
}

/// DJ-Modus als Kapsel-Schalter.
struct DJToggle: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        Button { store.setDJMode(!store.djMode) } label: {
            HStack(spacing: 5) {
                Image(systemName: "music.mic").font(.system(size: 11, weight: .semibold))
                Text("DJ").font(.system(size: 12, weight: .semibold))
            }
            .foregroundStyle(store.djMode ? Color.white : Color.secondary)
            .padding(.horizontal, 11)
            .padding(.vertical, 5)
            .background(Capsule().fill(store.djMode ? Theme.accent : Color.primary.opacity(0.09)))
            .contentShape(Capsule())
        }
        .buttonStyle(PressStyle())
        .animation(Theme.spring, value: store.djMode)
        .help("DJ-Modus: DjQwen wählt weiter und moderiert")
    }
}

struct TransportControls: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        HStack(spacing: 22) {
            Button { store.toggleShuffle() } label: {
                Image(systemName: "shuffle")
                    .foregroundStyle(store.shuffle ? Theme.accent : Color.secondary)
            }
            .help(store.shuffle ? "Zufall an" : "Zufall aus")

            Button { store.previous() } label: { Image(systemName: "backward.fill") }
                .help("Zurück (⌘←)")

            Button { store.togglePlay() } label: {
                Image(systemName: store.isPlaying ? "pause.fill" : "play.fill")
                    .font(.system(size: 14))
                    .contentTransition(.symbolEffect(.replace))
                    .foregroundStyle(Theme.canvas)
                    .frame(width: 36, height: 36)
                    .background(Circle().fill(Color.primary))
                    .contentShape(Circle())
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
        .buttonStyle(PressStyle(scale: 0.9))
        .font(.system(size: 14, weight: .semibold))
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
            HStack(spacing: 10) {
                Text(formatTime(shown))
                    .frame(width: 40, alignment: .trailing)
                AuraSlider(value: min(shown, max(duration, 1)), range: 0...max(duration, 1),
                           tint: Theme.accent,
                           onChange: { v in
                               if !dragging { dragging = true }
                               dragValue = v
                           },
                           onCommit: {
                               dragging = false
                               store.seek(to: dragValue)
                           },
                           disabled: duration <= 0)
                Text(duration > 0 ? formatTime(duration) : "–:––")
                    .frame(width: 40, alignment: .leading)
            }
            .font(.system(size: 11).monospacedDigit())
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
            AuraSlider(value: store.volume, range: 0...300,
                       tint: store.volume > 100 ? Color.orange : Theme.accent,
                       onChange: { store.setVolume($0) })
                .frame(width: 90)
            Text("\(Int(store.volume.rounded())) %")
                .font(.system(size: 11).monospacedDigit())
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
