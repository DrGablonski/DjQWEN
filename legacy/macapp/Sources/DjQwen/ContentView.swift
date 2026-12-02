import SwiftUI

struct ContentView: View {
    @EnvironmentObject var app: AppModel
    @EnvironmentObject var client: StatusClient

    @State private var spinning = false

    var body: some View {
        VStack(spacing: 12) {
            nowPlayingCard
            progressRow
            transportRow
            volumeRow
            queueSection
            footer
        }
        .padding(16)
        .frame(minWidth: 420, minHeight: 560)
        .background(Color(white: 0.09))
    }

    // ------------------------------------------------------- Now Playing
    private var nowPlayingCard: some View {
        HStack(spacing: 14) {
            // Bären-Bühne während der Bär tanzt, sonst das rotierende Cover.
            if client.showBaerStage {
                BaerStageView()
            } else {
                cover
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(client.status?.track?.title ?? "Nichts wird abgespielt")
                    .font(.title3.weight(.semibold))
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                Text(subline)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Text(stateLabel)
                    .font(.caption)
                    .foregroundStyle(.tertiary)
            }
            Spacer(minLength: 0)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 14).fill(Color(white: 0.14)))
        .onChange(of: client.isPlaying) { _, playing in spinning = playing }
        .onAppear { spinning = client.isPlaying }
    }

    /// Platzhalter-Plattencover: App-Icon im Kreis, dreht langsam bei Wiedergabe.
    private var cover: some View {
        Group {
            if let url = Bundle.module.url(forResource: "CoverIcon", withExtension: "png"),
               let img = NSImage(contentsOf: url) {
                Image(nsImage: img).resizable().scaledToFit().padding(6)
            } else {
                Image(systemName: "music.note").resizable().scaledToFit().padding(14)
            }
        }
        .frame(width: 92, height: 92)
        .background(Circle().fill(Color(white: 0.2)))
        .clipShape(Circle())
        .overlay(Circle().strokeBorder(Color.white.opacity(0.12), lineWidth: 1))
        .overlay(alignment: .center) {
            Image(systemName: "circle.fill")
                .font(.system(size: 10))
                .foregroundStyle(Color(white: 0.09))
        }
        .rotationEffect(.degrees(spinning ? 360 : 0))
        .animation(spinning ? .linear(duration: 24).repeatForever(autoreverses: false)
                             : .default, value: spinning)
    }

    private var subline: String {
        var parts: [String] = []
        if let up = client.status?.track?.uploader, !up.isEmpty { parts.append(up) }
        if let rq = client.status?.requester, !rq.isEmpty { parts.append("Wunsch: \(rq)") }
        return parts.isEmpty ? "DjQwen" : parts.joined(separator: " · ")
    }

    private var stateLabel: String {
        switch client.status?.state ?? "stopped" {
        case "playing": return "Wiedergabe"
        case "paused": return "Pausiert"
        default: return "Gestoppt"
        }
    }

    // ------------------------------------------------------- Fortschritt
    private var progressRow: some View {
        VStack(spacing: 2) {
            Slider(
                value: Binding(
                    get: { min(client.displayPosition, max(client.duration ?? 1, 1)) },
                    set: { client.displayPosition = $0 }
                ),
                in: 0...max(client.duration ?? 1, 1),
                onEditingChanged: { editing in
                    client.scrubbing = editing
                    if !editing { client.seek(client.displayPosition) }
                }
            )
            .disabled((client.duration ?? 0) <= 0)
            HStack {
                Text(mmss(client.displayPosition))
                Spacer()
                Text(client.duration.map(mmss) ?? "--:--")
            }
            .font(.caption)
            .foregroundStyle(.secondary)
            .monospacedDigit()
            if client.bpm > 0 {
                Text("BPM: \(client.bpm)")
                    .font(.caption2)
                    .foregroundStyle(.tertiary)
                    .monospacedDigit()
                    .frame(maxWidth: .infinity, alignment: .center)
            }
        }
    }

    // ------------------------------------------------------- Transport
    private var transportRow: some View {
        HStack(spacing: 30) {
            // previous: API kennt keine Vor-zurueck-Aktion -> platzhaltende Luecke.
            Image(systemName: "backward.fill")
                .font(.system(size: 20))
                .foregroundStyle(.tertiary)
                .help("Zurueck unterstuetzt die API nicht")
            Button { client.toggle() } label: {
                Image(systemName: client.isPlaying ? "pause.fill" : "play.fill")
                    .font(.system(size: 34))
            }
            .buttonStyle(.plain)
            Button { client.skip() } label: {
                Image(systemName: "forward.fill").font(.system(size: 24))
            }
            .buttonStyle(.plain)
            Button { client.stop() } label: {
                Image(systemName: "stop.fill").font(.system(size: 22))
            }
            .buttonStyle(.plain)
        }
        .foregroundStyle(.primary)
        .padding(.vertical, 4)
    }

    // ------------------------------------------------------- Lautstaerke
    private var volumeRow: some View {
        HStack(spacing: 10) {
            Image(systemName: "speaker.fill").foregroundStyle(.secondary)
            Slider(value: $client.volume, in: 0...100, step: 1,
                   onEditingChanged: { editing in
                       client.volumeEditing = editing
                       if !editing { client.commitVolume() }
                   })
            Image(systemName: "speaker.wave.3.fill").foregroundStyle(.secondary)
            Text("\(Int(client.volume))")
                .font(.caption).monospacedDigit().foregroundStyle(.secondary)
                .frame(width: 30, alignment: .trailing)
        }
    }

    // ------------------------------------------------------- Warteschlange
    private var queueSection: some View {
        let queue = client.status?.queue ?? []
        return VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("Warteschlange").font(.headline)
                Spacer()
                if !queue.isEmpty {
                    Button("Leeren") { client.clearQueue() }
                        .buttonStyle(.link)
                        .font(.caption)
                }
            }
            if queue.isEmpty {
                Text("–")
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .center)
                    .padding(.vertical, 12)
            } else {
                ScrollView {
                    LazyVStack(spacing: 3) {
                        ForEach(Array(queue.enumerated()), id: \.offset) { index, entry in
                            HStack(spacing: 8) {
                                Text("\(index + 1)")
                                    .font(.caption).monospacedDigit()
                                    .foregroundStyle(.secondary)
                                    .frame(width: 22, alignment: .trailing)
                                Text(shortKey(entry.key))
                                    .font(.callout.monospaced())
                                    .lineLimit(1)
                                Spacer()
                                Text(entry.requester)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                            .padding(.vertical, 4)
                            .padding(.horizontal, 8)
                            .background(RoundedRectangle(cornerRadius: 6)
                                .fill(Color.white.opacity(0.045)))
                            .contextMenu {
                                // API kennt kein Einzel-Entfernen -> queue_clear.
                                Button("Warteschlange leeren") { client.clearQueue() }
                            }
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func shortKey(_ key: String) -> String {
        key.count > 18 ? String(key.prefix(17)) + "…" : key
    }

    // ------------------------------------------------------- Fusszeile
    private var footer: some View {
        let s = client.status
        let mb = Double(s?.cacheBytes ?? 0) / 1_000_000
        return HStack(spacing: 8) {
            Circle()
                .fill(app.dotColor)
                .frame(width: 9, height: 9)
            Text("Jellyfin: \(s?.jellyfin == true ? "ja" : "nein") · Cache: "
                 + String(format: "%.1f", mb).replacingOccurrences(of: ".", with: ",") + " MB")
                .font(.caption)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .help(app.dotTooltip)
    }
}
