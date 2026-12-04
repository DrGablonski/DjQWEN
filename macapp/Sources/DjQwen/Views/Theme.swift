import AppKit
import SwiftUI

/// Design-Tokens im Stil eines ruhigen, dunklen Musikplayers: tiefer Canvas,
/// Serifen-Ueberschriften, Glas-Flaechen mit Haarlinie, weiche Federn bei Hover/Druck.
/// Akzent = DjQwen-Pink (Logo).
enum Theme {
    static let accent = Color(red: 1.0, green: 0.27, blue: 0.62)
    static let accentSecondary = Color(red: 0.55, green: 0.36, blue: 1.0)
    static let jellyfin = Color(red: 0.42, green: 0.36, blue: 0.95)
    static let youtube = Color(red: 0.93, green: 0.18, blue: 0.18)

    // Radien
    static let coverRadius: CGFloat = 8
    static let cardRadius: CGFloat = 14
    static let panelRadius: CGFloat = 18

    // Abstaende
    static let pageInset: CGFloat = 28
    /// Platz oberhalb der Seitenueberschrift (Ampel-Knoepfe des Fensters ohne Titelleiste).
    static let topRoom: CGFloat = 40

    /// Seitenhintergrund: fast schwarz (#121212) im dunklen, weiss im hellen Modus.
    static let canvas = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(red: 0.071, green: 0.071, blue: 0.071, alpha: 1)
            : NSColor.white
    })

    static var accentGradient: LinearGradient {
        LinearGradient(colors: [accent, accentSecondary], startPoint: .topLeading, endPoint: .bottomTrailing)
    }

    // Animationen
    static let spring = Animation.spring(duration: 0.3, bounce: 0.25)
    static let quick = Animation.easeOut(duration: 0.14)
}

// MARK: - Typografie

extension View {
    /// Serifen-Anzeigeschrift fuer Ueberschriften (Seitentitel, Regale).
    func display(_ size: CGFloat, weight: Font.Weight = .regular) -> some View {
        font(.system(size: size, weight: weight, design: .serif))
            .tracking(size > 30 ? -0.5 : 0)
    }
}

// MARK: - Flaechen

/// Glas-Karte mit Haarlinie – Standardflaeche fuer Gruppen, Kacheln, Panels.
struct GlassSurface: ViewModifier {
    var radius: CGFloat = Theme.cardRadius
    var fill: Double = 0.06
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        content
            .background(
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .fill(scheme == .dark ? Color.white.opacity(fill) : Color.black.opacity(fill * 0.7))
            )
            .overlay(
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .strokeBorder(.primary.opacity(0.08), lineWidth: 0.5)
            )
    }
}

extension View {
    func glassSurface(radius: CGFloat = Theme.cardRadius, fill: Double = 0.06) -> some View {
        modifier(GlassSurface(radius: radius, fill: fill))
    }
}

// MARK: - Interaktion

/// Gibt unter dem Klick nach: etwas kleiner und dunkler, federt zurueck.
struct PressStyle: ButtonStyle {
    var scale: CGFloat = 0.96

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? scale : 1)
            .opacity(configuration.isPressed ? 0.85 : 1)
            .animation(.spring(duration: 0.22, bounce: 0.3), value: configuration.isPressed)
    }
}

/// Cover hebt sich unter dem Mauszeiger (Feder + tieferer Schatten).
struct HoverLift: ViewModifier {
    var scale: CGFloat = 1.035
    @State private var hovering = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content
            .scaleEffect(hovering && !reduceMotion ? scale : 1)
            .shadow(color: .black.opacity(hovering ? 0.4 : 0.18), radius: hovering ? 14 : 5, y: hovering ? 8 : 2)
            .animation(Theme.spring, value: hovering)
            .onHover { hovering = $0 }
    }
}

extension View {
    func hoverLift(scale: CGFloat = 1.035) -> some View { modifier(HoverLift(scale: scale)) }
}

/// Zeilenhintergrund: sanftes Aufhellen bei Hover, staerker wenn ausgewaehlt/aktiv.
struct RowHighlight: ViewModifier {
    var active = false
    var radius: CGFloat = 10
    @State private var hovering = false

    func body(content: Content) -> some View {
        content
            .background(
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .fill(active ? Theme.accent.opacity(0.14) : Color.primary.opacity(hovering ? 0.07 : 0))
            )
            .contentShape(Rectangle())
            .onHover { h in withAnimation(Theme.quick) { hovering = h } }
    }
}

extension View {
    func rowHighlight(active: Bool = false, radius: CGFloat = 10) -> some View {
        modifier(RowHighlight(active: active, radius: radius))
    }
}

/// Runder Symbol-Knopf (Glas) – z. B. fuer Zurueck.
struct GlassCircleButton: View {
    let symbol: String
    var size: CGFloat = 30
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: size * 0.45, weight: .semibold))
                .frame(width: size, height: size)
                .background(.regularMaterial, in: Circle())
                .overlay(Circle().strokeBorder(.primary.opacity(0.10), lineWidth: 0.5))
                .contentShape(Circle())
        }
        .buttonStyle(PressStyle())
    }
}

/// Kapsel-Auswahl (Segmente) mit gleitender Markierung.
struct CapsulePicker<T: Hashable>: View {
    let items: [(T, String)]
    @Binding var selection: T
    @Namespace private var ns

    var body: some View {
        HStack(spacing: 2) {
            ForEach(items, id: \.0) { item in
                let on = item.0 == selection
                Button {
                    withAnimation(Theme.spring) { selection = item.0 }
                } label: {
                    Text(item.1)
                        .font(.system(size: 12, weight: on ? .semibold : .medium))
                        .foregroundStyle(on ? Color.primary : Color.secondary)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 5)
                        .background {
                            if on {
                                Capsule().fill(Color.primary.opacity(0.14))
                                    .matchedGeometryEffect(id: "pick", in: ns)
                            }
                        }
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
            }
        }
        .padding(3)
        .background(Capsule().fill(Color.primary.opacity(0.06)))
        .overlay(Capsule().strokeBorder(.primary.opacity(0.08), lineWidth: 0.5))
    }
}

// MARK: - Erscheinungsbild-Einstellung (Standard: dunkel)

enum AppearanceMode: String, CaseIterable, Identifiable {
    case dark, light, system
    var id: String { rawValue }

    var label: String {
        switch self {
        case .dark: return "Dunkel"
        case .light: return "Hell"
        case .system: return "Wie System"
        }
    }

    var colorScheme: ColorScheme? {
        switch self {
        case .dark: return .dark
        case .light: return .light
        case .system: return nil
        }
    }
}

// MARK: - Cover-Farbe

extension NSImage {
    /// Mittlere, leicht aufgesaettigte Farbe des Covers (fuer den Ambient-Hintergrund).
    func ambientColor() -> Color? {
        guard let cg = cgImage(forProposedRect: nil, context: nil, hints: nil) else { return nil }
        let n = 12
        var px = [UInt8](repeating: 0, count: n * n * 4)
        let space = CGColorSpaceCreateDeviceRGB()
        let drew: Bool = px.withUnsafeMutableBytes { raw in
            guard let ctx = CGContext(data: raw.baseAddress, width: n, height: n, bitsPerComponent: 8,
                                      bytesPerRow: n * 4, space: space,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            ctx.interpolationQuality = .medium
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: n, height: n))
            return true
        }
        guard drew else { return nil }
        var r = 0.0, g = 0.0, b = 0.0, w = 0.0
        for i in 0..<(n * n) {
            let pr = Double(px[i * 4]) / 255, pg = Double(px[i * 4 + 1]) / 255, pb = Double(px[i * 4 + 2]) / 255
            let mx = max(pr, pg, pb), mn = min(pr, pg, pb)
            let sat = mx > 0 ? (mx - mn) / mx : 0
            let weight = 0.15 + sat * sat + mx * 0.2      // bunte, nicht zu dunkle Pixel zaehlen mehr
            r += pr * weight; g += pg * weight; b += pb * weight; w += weight
        }
        guard w > 0 else { return nil }
        let base = NSColor(red: r / w, green: g / w, blue: b / w, alpha: 1)
        var h: CGFloat = 0, s: CGFloat = 0, v: CGFloat = 0, a: CGFloat = 0
        base.usingColorSpace(.deviceRGB)?.getHue(&h, saturation: &s, brightness: &v, alpha: &a)
        return Color(hue: Double(h), saturation: Double(min(1, s * 1.15)), brightness: Double(max(0.55, min(0.95, v))))
    }
}

// MARK: - Fensterhintergrund

/// Ambient-Hintergrund: Canvas + langsam driftende Farbfelder oben (Cover-Farbe + Akzent),
/// die nach unten im Canvas verlaufen – das Fenster wirkt aus einem Guss.
struct AmbientBackground: View {
    var tint: Color?
    var playing: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack(alignment: .top) {
            Theme.canvas
            TimelineView(.animation(minimumInterval: 1.0 / 24, paused: reduceMotion || !playing)) { ctx in
                let t = reduceMotion ? 0 : ctx.date.timeIntervalSinceReferenceDate
                let dx = CGFloat(sin(t / 9)) * 0.08
                let dy = CGFloat(cos(t / 11)) * 0.05
                ZStack {
                    RadialGradient(colors: [(tint ?? Theme.accent).opacity(0.55), .clear],
                                   center: UnitPoint(x: 0.22 + dx, y: 0.0 + dy),
                                   startRadius: 10, endRadius: 560)
                    RadialGradient(colors: [Theme.accentSecondary.opacity(tint == nil ? 0.22 : 0.18), .clear],
                                   center: UnitPoint(x: 0.85 - dx, y: 0.05 - dy),
                                   startRadius: 10, endRadius: 460)
                }
                .opacity(scheme == .dark ? 1 : 0.35)
            }
            .frame(height: 520)
            .mask(LinearGradient(colors: [.black, .black.opacity(0.5), .clear], startPoint: .top, endPoint: .bottom))
            .animation(.easeInOut(duration: 1.2), value: tint)
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
    }
}
