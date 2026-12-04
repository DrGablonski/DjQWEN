import CoreGraphics
import Foundation

/// Swift-Port der Regie aus musikbot/baer.py (Director + move_fit + MOVES), vereinfacht auf das,
/// was die App vom Beat-Stream kennt (Lautheit, BPM, Drop; Bass/Hoehen-Fokus fehlen -> 0).

/// Song-Zustand an einer Stelle (Zeiten in Sekunden, gleiche Zeitbasis wie `now`).
struct BaerSong {
    var energy = 0.0
    var bpm = 0.0
    var low = 0.0
    var bright = 0.0
    var section = "groove"     // drop | build | break | calm | groove
    var dropAt: Double?
    var audible = false
}

/// (Energie 0..1, Tempo -1 langsam/0/+1 schnell, Fokus, passende Songteile)
private let moves: [String: (Double, Int, String, [String])] = [
    "coffee": (0.05, -1, "", ["calm"]),
    "sway": (0.15, -1, "", ["calm", "break"]),
    "heart": (0.2, -1, "", ["calm", "break"]),
    "stretch": (0.25, -1, "", ["break"]),
    "bow": (0.3, -1, "", ["calm"]),
    "lookout": (0.35, 0, "", ["build"]),
    "wave": (0.35, 0, "", ["calm"]),
    "thumbsup": (0.4, 0, "", []),
    "knobs": (0.4, 0, "", ["build"]),
    "cue": (0.45, 0, "", ["build"]),
    "mix": (0.45, 0, "", []),
    "groove": (0.5, 0, "", []),
    "lowpump": (0.5, -1, "bass", ["break"]),
    "scratch": (0.55, 1, "bright", ["build"]),
    "shimmy": (0.55, 1, "bright", []),
    "pump": (0.6, 0, "bass", []),
    "clap": (0.65, 0, "", ["build"]),
    "crowdwave": (0.7, -1, "", ["break", "drop"]),
    "disco": (0.7, 0, "bright", []),
    "robot": (0.7, 1, "bright", []),
    "roof": (0.75, 0, "bass", ["drop"]),
    "fistpump": (0.75, 0, "bass", ["drop"]),
    "airdrum": (0.8, 1, "bright", []),
    "dab": (0.8, 0, "", ["drop"]),
    "cheer": (0.85, 0, "", ["drop"]),
    "spin": (0.85, 0, "", []),
    "headbang": (0.9, 1, "bass", ["drop"]),
    "jump": (0.95, 1, "bass", ["drop"]),
]
private let kindEnergy: [String: Double] = ["groove": 0.5, "hype": 0.8, "special": 0.3, "talk": 0.4, "shout": 0.6]
private let fastBPM = 124.0, slowBPM = 96.0
private let bassy = 0.32, brightT = 0.22

/// Wie gut passt der Move zur Stelle im Song? (> 0, groesser = besser)
func baerMoveFit(_ name: String, kind: String, _ st: BaerSong) -> Double {
    let (energy, tempo, focus, sections) = moves[name] ?? (kindEnergy[kind] ?? 0.5, 0, "", [])
    let d = (energy - st.energy) / 0.25
    var w = exp(-d * d)
    if st.bpm > 0, tempo != 0 {
        let fast = st.bpm >= fastBPM, slow = st.bpm < slowBPM
        w *= ((tempo > 0 && fast) || (tempo < 0 && slow)) ? 1.8 : (fast || slow) ? 0.5 : 1.0
    }
    if focus == "bass", st.low >= bassy { w *= 1.6 }
    if focus == "bright", st.bright >= brightT { w *= 1.6 }
    if sections.contains(st.section) { w *= 3.0 }
    return w + 0.03
}

/// Waehlt, welcher Loop laeuft: ruhige Stellen ruhige Moves, Build-ups schrauben, Drops Hype,
/// Breaks schunkeln; Reden bei Ansagen, Kaffee in Stille. Wechsel an Taktgrenzen; die letzten
/// Moves werden gemieden.
@MainActor
final class BaerDirector {
    static let grooveSwitch = 0.6
    static let hypeOnLoud = 0.4
    static let specialEvery = 4
    static let recentCount = 4
    static let xfade = 0.22

    let pack: BaerPack
    private(set) var clip: String
    private(set) var start = 0.0
    private(set) var prev: (name: String, start: Double)?
    private(set) var changedAt = -1e9
    private(set) var pending: (name: String, at: Double)?
    private(set) var planned = false
    private var recent: [String] = []
    private var bar = -1
    private var lastDrop: Double?
    private var specialsDue = 0
    private var section = "groove"
    private var decided: (start: Double, cyc: Int)?

    init(pack: BaerPack) {
        self.pack = pack
        self.clip = "" // wird unten gesetzt
        let first = pick(["groove"]) ?? pack.kind.keys.sorted().first ?? ""
        clip = first
        recent = [first]
        pack.prefetch([first, "coffee"])
    }

    private func pick(_ kinds: [String], avoid: String? = nil, st: BaerSong? = nil) -> String? {
        var names = kinds.flatMap { pack.names($0) }
        if names.isEmpty { return nil }
        let fresh = names.filter { $0 != avoid && !recent.contains($0) }
        if !fresh.isEmpty { names = fresh } else {
            let other = names.filter { $0 != avoid }
            if !other.isEmpty { names = other }
        }
        let weights = names.map { n -> Double in
            if let st { return baerMoveFit(n, kind: pack.kind[n] ?? "groove", st) }
            return n == "mix" ? 2.0 : 1.0
        }
        let total = weights.reduce(0, +)
        var r = Double.random(in: 0..<max(total, 1e-9))
        for (n, w) in zip(names, weights) {
            r -= w
            if r < 0 { return n }
        }
        return names.last
    }

    private func switchTo(_ name: String?, pos: Double, now: Double, atBeat: Bool = false,
                          planned isPlanned: Bool = false, cut: Bool = false) {
        pending = nil
        guard let name, name != clip else { return }
        let smooth = isPlanned && pack.edges.contains(clip) && pack.edges.contains(name)
        prev = (smooth || cut) ? nil : (clip, start)
        clip = name
        recent = Array((recent + [name]).suffix(Self.recentCount))
        start = isPlanned ? pos : (atBeat ? floor(pos) : floor(pos / 4) * 4)
        planned = smooth
        changedAt = now
        pack.prefetch([name])
    }

    func update(pos: Double, now: Double, st: BaerSong, talking: Bool) {
        let barNow = Int(floor(pos / 4))
        let hypeKind = pack.names("hype").isEmpty ? "groove" : "hype"
        if talking {
            let tk = pack.names("talk").isEmpty ? "groove" : "talk"
            if pack.kind[clip] != tk {
                switchTo(pick([tk], avoid: clip), pos: pos, now: now, atBeat: true)
            } else if barNow != bar, Double.random(in: 0..<1) < 0.5 {
                switchTo(pick([tk], avoid: clip), pos: pos, now: now)
            }
            bar = barNow
            return
        }
        bar = barNow
        let dropWindow = 8 * 60 / max(60, st.bpm > 0 ? st.bpm : 120)
        let drop = st.dropAt.map { now - $0 < dropWindow && now >= $0 } ?? false
        var song = st
        if drop { song.section = "drop" }
        if drop, st.dropAt != lastDrop {              // Drop: sofort (naechster Beat) jubeln
            lastDrop = st.dropAt
            switchTo(pick([hypeKind], avoid: clip, st: song), pos: pos, now: now, atBeat: true, cut: true)
            return
        }
        if let p = pending, pos >= p.at { switchTo(p.name, pos: p.at, now: now, planned: true) }
        // Entscheidung im letzten Beat jedes 4er-Loops: alter Clip laeuft ueber seinen Ausstieg,
        // der neue steigt von der Grundpose ein.
        let rel = pos - start
        let cyc = Int(floor(rel / 4))
        if rel - Double(cyc) * 4 < 3 || (decided?.start == start && decided?.cyc == cyc) || pending != nil { return }
        decided = (start, cyc)
        if let choice = decide(st, song, drop: drop, hypeKind: hypeKind), choice != clip {
            pending = (choice, start + 4 * Double(cyc + 1))
            pack.prefetch([choice])
        }
    }

    private func decide(_ st: BaerSong, _ song: BaerSong, drop: Bool, hypeKind: String) -> String? {
        let kind = pack.kind[clip]
        let sec = song.section
        let energy = song.energy
        let changed = sec != section
        section = sec
        if !st.audible { return pack.kind["coffee"] != nil ? "coffee" : pick(["groove"]) }
        if drop { return pick([hypeKind], avoid: clip, st: song) }
        if sec == "build" { return pick(["groove", "special", "hype"], avoid: clip, st: song) }
        if sec == "break" || sec == "calm" {
            if changed || kind == "hype" || Double.random(in: 0..<1) < 0.4 {
                return pick(["groove", "special"], avoid: clip, st: song)
            }
            return nil
        }
        if energy > 0.55, Double.random(in: 0..<1) < Self.hypeOnLoud * (0.5 + energy) {
            return pick([hypeKind], avoid: clip, st: song)
        }
        specialsDue += 1
        if specialsDue >= Self.specialEvery, !pack.names("special").isEmpty, Double.random(in: 0..<1) < 0.5 {
            specialsDue = 0
            return pick(["special"], avoid: clip, st: song)
        }
        if kind != "groove" || Double.random(in: 0..<1) < Self.grooveSwitch * (0.6 + 0.6 * energy) {
            return pick(["groove"], avoid: clip, st: song)
        }
        return nil
    }

    /// Bild des Baeren: (aktuell, vorheriger Clip fuer Ueberblendung, Blend 0..1 des neuen).
    func bearImages(now: Double, pos: Double, talking: Bool) -> (cur: CGImage?, old: CGImage?, fade: Double) {
        var name = clip
        if talking, pack.talking.contains(name), mouthOpen(now) { name += "_open" }
        let rel = pos - start
        var img: CGImage?
        if let p = pending, pack.edges.contains(clip), pack.edges.contains(p.name), p.at - 1 <= pos, pos < p.at {
            img = pack.edgeFrame(clip, "out", u: pos - (p.at - 1))
        } else if planned, rel >= 0, rel < 1, pack.edges.contains(clip) {
            img = pack.edgeFrame(clip, "in", u: rel)
        } else {
            img = pack.frameAt(name, beats: rel)
        }
        var old: CGImage?
        var fade = 1.0
        if let pv = prev {
            let f = (now - changedAt) / Self.xfade
            if f >= 0, f < 1 {
                old = pack.frameAt(pv.name, beats: pos - pv.start)
                fade = f * f * (3 - 2 * f)
            }
        }
        return (img ?? old, old, fade)
    }

    private func mouthOpen(_ now: Double) -> Bool { sin(now * 17) + sin(now * 7.3) > 0.2 }
}
