import SwiftUI

private let baerHues: [(Double, Double, Double)] = [(255, 60, 200), (60, 220, 255), (255, 200, 40), (120, 255, 120)]

/// Layout wie in baer.py: Boden/Kopf des Baeren aus den Anker-Zeilen, Buehne/Pult in derselben Skala.
private struct BaerGeometry {
    let W: Double, H: Double
    let s: Double          // Punkte je Quellpixel
    let topY: Double       // Oberkante der Clip-/Pult-Bilder

    init(pack: BaerPack, size: CGSize) {
        W = size.width; H = size.height
        if let floorY = pack.anchorFloor, let head = pack.anchorHead {
            s = (0.935 - 0.10) * H / (floorY - head)
            topY = 0.10 * H - head * s
        } else {
            s = 0.9 * H / pack.frameSize.height
            topY = 0.05 * H
        }
    }

    func x0(width: Double) -> Double { (W - width * s) / 2 }
}

/// Zeichnet eine Szene: Buehne -> Scheinwerfer/EQ -> Pult (Basis + Leuchtflaechen) -> Baer.
struct BaerClipScene: View {
    let pack: BaerPack
    let scene: BaerScene
    let size: CGSize

    var body: some View {
        let g = BaerGeometry(pack: pack, size: size)
        ZStack(alignment: .topLeading) {
            Color(red: 0.03, green: 0.02, blue: 0.055)
            stageLayer(g)
            lightsLayer(g)
            deskLayer(g)
            bearLayer(g)
        }
        .frame(width: size.width, height: size.height, alignment: .topLeading)
        .clipped()
    }

    // MARK: Buehne

    @ViewBuilder
    private func stageLayer(_ g: BaerGeometry) -> some View {
        if let st = pack.stage {
            Image(decorative: st.bg, scale: 1)
                .resizable().interpolation(.high)
                .frame(width: st.size.width * g.s, height: st.size.height * g.s)
                .opacity(0.78 + 0.22 * scene.bass)
                .offset(x: g.x0(width: st.size.width), y: g.topY - st.oy * g.s)
        } else {
            LinearGradient(colors: [Color(red: 0.10, green: 0.05, blue: 0.18), .black.opacity(0.9)],
                           startPoint: .top, endPoint: .bottom)
                .frame(width: g.W, height: g.H)
        }
    }

    private func lightsLayer(_ g: BaerGeometry) -> some View {
        let spots: [CGPoint] = {
            guard let st = pack.stage, !st.spots.isEmpty else {
                return (0..<4).map { CGPoint(x: g.W * (0.15 + 0.23 * Double($0)), y: 0) }
            }
            let x0 = g.x0(width: st.size.width), y0 = g.topY - st.oy * g.s
            return st.spots.map { CGPoint(x: x0 + $0.x * g.s, y: y0 + $0.y * g.s) }
                .filter { $0.y >= -20 && $0.y < g.H * 0.5 }
        }()
        let eqBox: CGRect? = pack.stage.flatMap { st in
            st.eq.map { r in
                let x0 = g.x0(width: st.size.width), y0 = g.topY - st.oy * g.s
                return CGRect(x: x0 + r.minX * g.s, y: y0 + r.minY * g.s, width: r.width * g.s, height: r.height * g.s)
            }
        }
        return Canvas { ctx, sz in
            let W = sz.width, H = sz.height
            // Scheinwerfer: Kegel pulsieren im Takt, Farbe wechselt alle 4 Beats.
            for (i, p) in spots.enumerated() {
                let hc = baerHues[(i + scene.block) % baerHues.count]
                let x = p.x + sin(scene.now * 0.7 + Double(i) * 1.3) * W * 0.12
                let wid = W * (0.07 + 0.03 * scene.pulse)
                var path = Path()
                path.move(to: CGPoint(x: p.x - 3, y: p.y))
                path.addLine(to: CGPoint(x: p.x + 3, y: p.y))
                path.addLine(to: CGPoint(x: x + wid, y: H))
                path.addLine(to: CGPoint(x: x - wid, y: H))
                path.closeSubpath()
                let a = (14 + 40 * scene.pulse * scene.loud) / 255
                ctx.fill(path, with: .color(Color(red: hc.0 / 255, green: hc.1 / 255, blue: hc.2 / 255).opacity(a)))
            }
            // EQ-Wand: Punktsaeulen links/rechts vom Baeren, Bass innen, Hoehen aussen.
            guard let box = eqBox, !scene.bands.isEmpty else { return }
            let cell = max(3, H / 70)
            let rows = max(4, Int(box.height / cell))
            let n = scene.bands.count
            let sides: [(Double, Double, Bool)] = [(box.minX, min(W * 0.36, box.maxX), true),
                                                   (max(W * 0.64, box.minX), box.maxX, false)]
            for (a, b, left) in sides where b - a > cell * 2 {
                let cols = max(4, Int((b - a) / (cell * 1.6)))
                var path = Path()
                for c in 0..<cols {
                    let f = Double(c) / Double(max(1, cols - 1))
                    let band = Int(((left ? 1 - f : f) * Double(n - 1)).rounded())
                    let lit = Int(scene.bands[band] * Double(rows))
                    let cx = a + (b - a) * (Double(c) + 0.5) / Double(cols)
                    for r in 0..<lit {
                        let y = box.maxY - Double(r + 1) * cell
                        path.addRect(CGRect(x: cx - cell * 0.32, y: y + cell * 0.2, width: cell * 0.64, height: cell * 0.6))
                    }
                }
                ctx.fill(path, with: .color(left ? Color(red: 0.8, green: 0.35, blue: 1).opacity(0.7)
                                                  : Color(red: 0.3, green: 0.55, blue: 1).opacity(0.7)))
            }
        }
        .frame(width: size.width, height: size.height)
        .allowsHitTesting(false)
    }

    // MARK: Pult

    @ViewBuilder
    private func deskLayer(_ g: BaerGeometry) -> some View {
        if let d = pack.desk {
            let dw = d.size.width * g.s, dh = d.size.height * g.s
            let dx = g.x0(width: d.size.width), dy = g.topY
            ZStack(alignment: .topLeading) {
                Image(decorative: d.base, scale: 1).resizable().interpolation(.high)
                    .frame(width: dw, height: dh).offset(x: dx, y: dy)
                glow(d, "edges", 0.3 + 0.7 * scene.pulse * (0.35 + 0.65 * scene.loud), g)
                glow(d, "pads", 0.35 + 0.65 * scene.pulse, g)
                glow(d, "front", 0.12 + 0.88 * scene.bass, g)
                ForEach(0..<scene.meters.count, id: \.self) { i in
                    if let r = d.regions["meter_\(i)"] {
                        let lit = max(0, min(1, scene.meters[i]))
                        if lit > 0.03 {
                            let top = r.maxY - lit * r.height
                            glowRect(d, CGRect(x: r.minX, y: top, width: r.width, height: r.maxY - top), 1, g)
                        }
                    }
                }
                glow(d, "jog_L", 0.45 + 0.55 * scene.loud, g)
                glow(d, "jog_R", 0.45 + 0.55 * scene.loud, g)
                jogDots(d, g)
            }
        }
    }

    @ViewBuilder
    private func glow(_ d: BaerPack.DeskInfo, _ name: String, _ k: Double, _ g: BaerGeometry) -> some View {
        if let r = d.regions[name] { glowRect(d, r, k, g) }
    }

    /// Leuchtbild nur in `r` (Quellpixel) ueber die gedimmte Basis legen.
    @ViewBuilder
    private func glowRect(_ d: BaerPack.DeskInfo, _ r: CGRect, _ k: Double, _ g: BaerGeometry) -> some View {
        if k > 0.03 {
            Image(decorative: d.glow, scale: 1).resizable().interpolation(.high)
                .frame(width: d.size.width * g.s, height: d.size.height * g.s, alignment: .topLeading)
                .mask(alignment: .topLeading) {
                    Rectangle()
                        .frame(width: r.width * g.s, height: r.height * g.s)
                        .offset(x: r.minX * g.s, y: r.minY * g.s)
                }
                .opacity(min(1, k))
                .offset(x: g.x0(width: d.size.width), y: g.topY)
        }
    }

    /// Jogwheels: heller Punkt kreist im Takt.
    private func jogDots(_ d: BaerPack.DeskInfo, _ g: BaerGeometry) -> some View {
        let x0 = g.x0(width: d.size.width)
        return Canvas { ctx, _ in
            for (j, name) in ["jog_L", "jog_R"].enumerated() {
                guard let r = d.regions[name] else { continue }
                let cx = x0 + (r.midX) * g.s, cy = g.topY + r.midY * g.s
                let rx = r.width * g.s / 2 * 0.62, ry = r.height * g.s / 2 * 0.62
                let ang = scene.pos * .pi / 2 * (j == 0 ? 1 : -1) + Double(j) * .pi
                let px = cx + rx * cos(ang), py = cy + ry * sin(ang)
                let rad = max(1.5, g.H / 200)
                ctx.fill(Path(ellipseIn: CGRect(x: px - rad, y: py - rad * 0.6, width: rad * 2, height: rad * 1.2)),
                         with: .color(Color(red: 0.92, green: 0.94, blue: 1).opacity(0.9)))
            }
        }
        .frame(width: g.W, height: g.H)
        .allowsHitTesting(false)
    }

    // MARK: Baer

    @ViewBuilder
    private func bearLayer(_ g: BaerGeometry) -> some View {
        if let cur = scene.cur {
            let w = Double(cur.width) * g.s, h = Double(cur.height) * g.s
            let x = (g.W - w) / 2
            ZStack(alignment: .topLeading) {
                if let old = scene.old, scene.fade < 1 {
                    Image(decorative: old, scale: 1).resizable().interpolation(.high)
                        .frame(width: Double(old.width) * g.s, height: Double(old.height) * g.s)
                        .offset(x: (g.W - Double(old.width) * g.s) / 2, y: g.topY)
                }
                Image(decorative: cur, scale: 1).resizable().interpolation(.high)
                    .frame(width: w, height: h)
                    .opacity(scene.old != nil ? scene.fade : 1)
                    .offset(x: x, y: g.topY)
            }
        }
    }
}
