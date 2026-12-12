import AppKit
import SwiftUI

/// Baer-Posen aus den Sprites (Resources/baer_*.png, aus djqwen/baer_assets).
enum BaerPose: String, CaseIterable {
    case idle, cheer, jump, talk
}

@MainActor
enum BaerSprites {
    private static var cache: [BaerPose: NSImage] = [:]

    static func image(_ pose: BaerPose) -> NSImage? {
        if let img = cache[pose] { return img }
        guard let img = AppResources.image("baer_\(pose.rawValue)") else { return nil }
        cache[pose] = img
        return img
    }

    static let club: NSImage? = AppResources.image("baer_club", "jpg")
}

/// Was der Baer zu einem Zeitpunkt tut – reine Funktion der Beat-Daten.
struct BaerFrame {
    var pose: BaerPose
    var scaleY: Double        // Stauchen/Strecken im Takt (1 = normal)
    var offsetY: Double       // Huepfer (Anteil der Buehnenhoehe, negativ = hoch)
    var tilt: Double          // leichtes Wippen (Grad)
    var pulse: Double         // 0..1, 1 auf dem Schlag
    var flash: Double         // 0..1 Drop-Blitz
    var zoom: Double          // Drop-Zoom-Stoss
    var hue: Double           // 0..1 Lichtfarbe (wechselt alle 4 Schlaege)

    @MainActor
    static func compute(store: AppStore, date: Date) -> BaerFrame {
        let playing = store.isPlaying
        let speaking = store.dj.speaking
        let energy = playing ? min(1, max(0, store.beat.energy)) : 0
        let beatPos = playing ? store.beatPosition(at: date) : 0
        let hasBeat = playing && store.beat.bpm > 0
        let phase = beatPos - floor(beatPos)
        let beatIndex = Int(floor(beatPos))
        let t = date.timeIntervalSinceReferenceDate

        // Puls: 1 auf dem Schlag, weich abfallend (wie legacy baer.py).
        let pulse = hasBeat ? 0.5 + 0.5 * cos(2 * .pi * phase) : 0.5 + 0.5 * sin(t * 1.3)
        let amp = hasBeat ? 0.25 + 0.75 * energy : 0.15

        // Drop: 1,6 s Jubeln, Blitz + Zoom klingen exponentiell ab.
        var sinceDrop = Double.infinity
        if let d = store.lastDrop { sinceDrop = date.timeIntervalSince(d) }
        let dropActive = playing && sinceDrop >= 0 && sinceDrop < 1.6

        let pose: BaerPose
        if speaking {
            pose = .talk
        } else if dropActive {
            pose = beatIndex % 2 == 0 ? .cheer : .jump
        } else if hasBeat && energy > 0.85 && beatIndex % 8 == 7 {
            pose = .jump
        } else {
            pose = .idle
        }

        let scaleY = 1 - 0.05 * pulse * amp + 0.02 * amp
        var hop = hasBeat ? -0.03 * amp * pow(sin(.pi * phase), 2) : 0
        if pose == .jump { hop -= 0.04 * sin(.pi * phase) }
        let tilt = speaking ? 2 * sin(t * 6) : (hasBeat ? 2.5 * amp * sin(.pi * beatPos) : 1.5 * sin(t * 0.8))
        let flash = sinceDrop.isFinite && sinceDrop >= 0 ? 0.35 * exp(-sinceDrop * 12) : 0
        let zoom = sinceDrop.isFinite && sinceDrop >= 0 ? 1 + 0.06 * exp(-sinceDrop * 4.5) : 1
        let hue = Double((beatIndex / 4) % 6) / 6

        return BaerFrame(pose: pose, scaleY: scaleY, offsetY: hop, tilt: tilt, pulse: pulse,
                         flash: flash, zoom: zoom, hue: hue)
    }
}

/// Native Baer-Buehne. Mit Clip-Paket (Resources/BaerClips): beat-synchroner Plüsch-Bär v3 mit
/// Buehne, Pult und Scheinwerfern. Ohne Paket: die alten 4 Sprites (Fallback).
struct BaerStageView: View {
    @Environment(AppStore.self) private var store
    var showsCaption = true

    var body: some View {
        Group {
            if let engine = BaerEngine.shared {
                clipStage(engine)
            } else {
                spriteStage
            }
        }
        .overlay(alignment: .bottom) {
            if showsCaption, store.dj.speaking, !store.dj.text.isEmpty {
                DJCaption(text: store.dj.text)
                    .padding(12)
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .overlay(alignment: .topTrailing) {
            if store.isPlaying, store.bpm > 0 {
                Text("\(Int(store.bpm.rounded())) BPM")
                    .font(.caption.monospacedDigit().weight(.semibold))
                    .padding(.horizontal, 8).padding(.vertical, 4)
                    .background(.black.opacity(0.45), in: Capsule())
                    .foregroundStyle(.white)
                    .padding(10)
            }
        }
        .overlay { BaerReactionOverlay() }
        .contentShape(Rectangle())
        .onTapGesture { BaerReactions.shared.wave() }
        .animation(.easeInOut(duration: 0.25), value: store.dj.speaking)
        .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        .accessibilityLabel("Bär-DJ")
        .accessibilityAction(named: "Bär grüßen") { BaerReactions.shared.wave() }
    }

    private func clipStage(_ engine: BaerEngine) -> some View {
        // Der Bär lebt auch im Leerlauf (Kaffee-Clip), daher immer ~30 fps solange die Ansicht steht.
        TimelineView(.animation(minimumInterval: 1.0 / 30.0)) { context in
            let scene = engine.advance(store: store, date: context.date)
            let f = BaerFrame.compute(store: store, date: context.date)
            GeometryReader { geo in
                BaerClipScene(pack: engine.pack, scene: scene, size: geo.size)
                    .overlay(Color.white.opacity(f.flash).allowsHitTesting(false))
                    .scaleEffect(f.zoom, anchor: UnitPoint(x: 0.5, y: 0.45))
                    .frame(width: geo.size.width, height: geo.size.height)
                    .clipped()
            }
        }
    }

    /// Fallback: analytisch animierte Einzelbilder.
    private var spriteStage: some View {
        let animating = store.isPlaying || store.dj.speaking
        return TimelineView(.animation(minimumInterval: 1.0 / 60.0, paused: !animating)) { context in
            let f = BaerFrame.compute(store: store, date: context.date)
            GeometryReader { geo in
                ZStack {
                    backdrop(f)
                    lights(f, size: geo.size)
                    bear(f, size: geo.size)
                    Color.white.opacity(f.flash).allowsHitTesting(false)
                }
                .scaleEffect(f.zoom)
                .frame(width: geo.size.width, height: geo.size.height)
                .clipped()
            }
        }
    }

    @ViewBuilder
    private func backdrop(_ f: BaerFrame) -> some View {
        ZStack {
            Color(red: 0.05, green: 0.03, blue: 0.09)
            if let club = BaerSprites.club {
                Image(nsImage: club)
                    .resizable()
                    .scaledToFill()
                    .opacity(0.55 + 0.25 * f.pulse * (store.isPlaying ? 1 : 0.3))
            }
            LinearGradient(colors: [.clear, .black.opacity(0.65)], startPoint: .center, endPoint: .bottom)
        }
    }

    private func lights(_ f: BaerFrame, size: CGSize) -> some View {
        let t = Date().timeIntervalSinceReferenceDate
        return ZStack {
            ForEach(0..<4, id: \.self) { i in
                let hue = (f.hue + Double(i) * 0.17).truncatingRemainder(dividingBy: 1)
                let sway = sin(t * 0.7 + Double(i) * 1.3) * 18
                LinearGradient(colors: [Color(hue: hue, saturation: 0.8, brightness: 1).opacity(0.10 + 0.35 * f.pulse),
                                        .clear],
                               startPoint: .top, endPoint: .bottom)
                    .frame(width: size.width * 0.16, height: size.height * 1.1)
                    .rotationEffect(.degrees(sway + Double(i - 2) * 12), anchor: .top)
                    .offset(x: size.width * (-0.36 + 0.24 * Double(i)), y: -size.height * 0.05)
                    .blendMode(.screen)
            }
        }
        .allowsHitTesting(false)
    }

    @ViewBuilder
    private func bear(_ f: BaerFrame, size: CGSize) -> some View {
        let h = size.height * 0.72
        if let img = BaerSprites.image(f.pose) ?? BaerSprites.image(.idle) {
            Image(nsImage: img)
                .resizable()
                .interpolation(.high)
                .scaledToFit()
                .frame(height: h)
                .scaleEffect(x: 2 - f.scaleY, y: f.scaleY, anchor: .bottom)
                .rotationEffect(.degrees(f.tilt), anchor: .bottom)
                .offset(y: size.height * (0.12 + f.offsetY))
                .shadow(color: .black.opacity(0.5), radius: 12, y: 6)
        } else {
            Image(systemName: "pawprint.fill")
                .font(.system(size: h * 0.4))
                .foregroundStyle(.white.opacity(0.7))
                .scaleEffect(f.scaleY)
        }
    }
}

/// „DJ spricht“-Untertitel.
struct DJCaption: View {
    let text: String

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "waveform")
                .foregroundStyle(Theme.accent)
                .symbolEffect(.variableColor.iterative, options: .repeating)
            Text(text)
                .font(.callout.weight(.medium))
                .foregroundStyle(.white)
                .lineLimit(3)
                .multilineTextAlignment(.leading)
        }
        .padding(.horizontal, 14).padding(.vertical, 10)
        .background(.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }
}
