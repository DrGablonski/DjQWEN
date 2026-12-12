import CoreGraphics
import Foundation

/// Alles, was die Buehne fuer ein Bild braucht.
struct BaerScene {
    var cur: CGImage?
    var old: CGImage?
    var fade = 1.0               // Anteil des neuen Bilds bei der Ueberblendung
    var now = 0.0
    var pos = 0.0                // Tanz-Beats
    var pulse = 0.5              // 1 auf dem Schlag
    var bass = 0.0
    var loud = 0.0
    var block = 0                // alle 4 Beats wechselt die Lichtfarbe
    var bands: [Double] = []     // synthetische EQ-Baender
    var meters: [Double] = []    // Pult-Pegel
}

/// Beat-Uhr + Regie fuer das Clip-Paket. Eigene Uhr im Tanztempo (halbes Tempo > 135 BPM),
/// weich an die Schlaege des Beat-Streams gezogen – so springt der Loop nie.
@MainActor
final class BaerEngine {
    static let shared: BaerEngine? = BaerPack.shared.map { BaerEngine(pack: $0) }

    static let halfTimeAbove = 135.0
    static let calmBPM = 72.0

    let pack: BaerPack
    let director: BaerDirector
    private var pos = 0.0
    private var lastT: Double?
    private var danceBPM = 110.0
    private var fastE = 0.0, slowE = 0.0
    private var audibleSeconds = 0.0
    private var bass = 0.0, loud = 0.0
    private var meters = [Double](repeating: 0, count: 8)
    private var eq = [Double](repeating: 0, count: 12)
    private var last = BaerScene()

    init(pack: BaerPack) {
        self.pack = pack
        self.director = BaerDirector(pack: pack)
    }

    func advance(store: AppStore, date: Date) -> BaerScene {
        let now = date.timeIntervalSinceReferenceDate
        guard let lt = lastT else { lastT = now; return render(now: now, store: store, st: BaerSong(), talking: false) }
        let dt = max(0, min(0.25, now - lt))
        if dt < 0.001 { return last }
        lastT = now

        let playing = store.isPlaying
        let talking = store.dj.speaking
        let beat = store.beat
        let energy = playing ? min(1, max(0, beat.energy)) : 0
        let bpmM = playing ? beat.bpm : 0
        let audible = playing && (bpmM > 0 || energy > 0.02)

        // Tempo: gemessenes BPM, bei schnellen Songs halbes Tempo; ruhig (72) bei Stille/Ansage.
        let calm = (talking || !audible)
        if bpmM > 0 {
            let target = bpmM > Self.halfTimeAbove ? bpmM / 2 : bpmM
            let rate = abs(target - danceBPM) > 0.15 * danceBPM ? 0.3 : 0.05
            danceBPM += (target - danceBPM) * rate
        }
        pos += dt * (calm ? Self.calmBPM : danceBPM) / 60
        if !calm, bpmM > 0 {
            let grid = bpmM > Self.halfTimeAbove ? 0.5 : 1.0
            let target = store.beatPosition(at: date) * grid
            let err = target - pos
            let wrapped = err - grid * (err / grid).rounded()
            pos += wrapped * (1 - exp(-dt / 0.25))
        }

        // Song-Gefuehl: schnell/langsam geglaettete Lautheit -> Songteil.
        if audible {
            audibleSeconds += dt
            fastE = audibleSeconds == dt ? energy : fastE + (energy - fastE) * (1 - exp(-dt / 1.5))
            slowE = audibleSeconds == dt ? energy : slowE + (energy - slowE) * (1 - exp(-dt / 8))
        } else {
            audibleSeconds = 0
        }
        var dropAt = playing ? store.lastDrop?.timeIntervalSinceReferenceDate : nil
        // Reaktion auf eine Nutzergeste: wie ein Drop behandeln -> sofort jubeln, auch in der Pause.
        if let r = BaerReactions.shared.date?.timeIntervalSinceReferenceDate, (now - r < 2) && r > (dropAt ?? 0) {
            dropAt = r
        }
        var section = "groove"
        if let d = dropAt, now - d >= 0, now - d < 6 { section = "drop" }
        else if audibleSeconds < 5 { section = fastE < 0.35 ? "calm" : "groove" }
        else if audibleSeconds > 20, slowE > 0.25, fastE < 0.6 * slowE { section = "break" }
        else if audibleSeconds > 8, fastE > 1.12 * slowE, fastE - slowE > 0.05 { section = "build" }
        else if slowE < 0.35 { section = "calm" }
        let st = BaerSong(energy: audible ? fastE : 0, bpm: bpmM, low: 0, bright: 0,
                          section: section, dropAt: dropAt, audible: audible)
        director.update(pos: pos, now: now, st: st, talking: talking)
        return render(now: now, store: store, st: st, talking: talking, dt: dt)
    }

    private func render(now: Double, store: AppStore, st: BaerSong, talking: Bool, dt: Double = 0.033) -> BaerScene {
        let ph = pos - floor(pos)
        let pulse = 0.5 + 0.5 * cos(2 * .pi * ph)
        let rawE = store.isPlaying ? min(1, max(0, store.beat.energy)) : 0
        bass += (rawE * (0.45 + 0.55 * pulse) - bass) * (1 - exp(-dt / 0.08))
        loud += (rawE - loud) * (1 - exp(-dt / 0.3))
        for b in eq.indices {
            var lvl = st.audible ? loud * (0.35 + 0.65 * pow(abs(sin(pos * .pi * (0.5 + 0.23 * Double(b)) + Double(b) * 1.7)), 1.6)) : 0
            if b < 3 { lvl *= 0.6 + 0.4 * pulse }
            eq[b] = max(lvl, eq[b] * 0.86)
        }
        for i in meters.indices {
            let t = min(1, bass * (0.75 + 0.1 * Double(i % 2)) + 0.35 * loud + 0.08 * sin(now * 13 + Double(i) * 2))
            meters[i] += (max(0, t) - meters[i]) * 0.5
        }
        let imgs = director.bearImages(now: now, pos: pos, talking: talking)
        let scene = BaerScene(cur: imgs.cur, old: imgs.old, fade: imgs.fade, now: now, pos: pos, pulse: pulse,
                              bass: bass, loud: loud, block: max(0, Int(floor(pos))) / 4,
                              bands: eq, meters: meters)
        last = scene
        return scene
    }
}
