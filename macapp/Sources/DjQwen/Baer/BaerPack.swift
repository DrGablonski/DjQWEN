import AppKit
import Foundation
import ImageIO

/// Baer-Clip-Paket (Format von tools/baer3d/pack.py): manifest.json + je Clip ein Ordner mit
/// WebP-/PNG-Frames (4 Beats pro Clip, `fpb` Frames je Beat), optional desk/ und stage/.
/// Frames werden lazy dekodiert und in einem Byte-begrenzten LRU-Cache gehalten;
/// `prefetch` dekodiert die naechsten Clips im Hintergrund.
final class BaerPack: @unchecked Sendable {
    struct DeskInfo {
        var size: CGSize
        var regions: [String: CGRect]   // Quellpixel (x0,y0,x1,y1 -> Rect)
        var base: CGImage
        var glow: CGImage
    }
    struct StageInfo {
        var size: CGSize
        var oy: Double
        var eq: CGRect?
        var spots: [CGPoint]
        var bg: CGImage
    }

    let root: URL
    let fpb: Int
    let beats: Int
    private(set) var clips: [String: [URL]] = [:]       // Variante -> sortierte Frames
    private(set) var kind: [String: String] = [:]
    private(set) var talking: Set<String> = []           // Clips mit "_open"-Variante (Mund auf)
    private(set) var edges: Set<String> = []             // Clips mit @in/@out
    private(set) var frameSize = CGSize(width: 1, height: 1)
    private(set) var anchorFloor: Double?
    private(set) var anchorHead: Double?
    private(set) var desk: DeskInfo?
    private(set) var stage: StageInfo?

    // MARK: Laden

    /// Sucht das Paket: Application Support (vom Nutzer abgelegt) > $DJQWEN_BAER_PACK > App-Bundle.
    static func locate() -> URL? {
        var candidates: [URL] = []
        if let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first {
            candidates.append(support.appendingPathComponent("DjQwen/BaerClips", isDirectory: true))
        }
        if let env = ProcessInfo.processInfo.environment["DJQWEN_BAER_PACK"], !env.isEmpty {
            candidates.append(URL(fileURLWithPath: env, isDirectory: true))
        }
        if let u = AppResources.bundle?.url(forResource: "BaerClips", withExtension: nil) { candidates.append(u) }
        if let u = Bundle.main.url(forResource: "BaerClips", withExtension: nil) { candidates.append(u) }
        return candidates.first {
            FileManager.default.fileExists(atPath: $0.appendingPathComponent("manifest.json").path)
        }
    }

    /// Einmal pro Prozess geladen; nil = kein (brauchbares) Paket -> Sprite-Fallback.
    static let shared: BaerPack? = {
        guard let url = locate() else { return nil }
        return BaerPack(root: url)
    }()

    init?(root: URL) {
        self.root = root
        guard let data = try? Data(contentsOf: root.appendingPathComponent("manifest.json")),
              let m = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let clipInfo = m["clips"] as? [String: Any] else { return nil }
        fpb = max(1, (m["fpb"] as? NSNumber)?.intValue ?? 16)
        beats = max(1, (m["beats"] as? NSNumber)?.intValue ?? 4)
        if let a = m["anchors"] as? [String: Any],
           let f = (a["floor"] as? NSNumber)?.doubleValue, let h = (a["head"] as? NSNumber)?.doubleValue, f > h {
            anchorFloor = f; anchorHead = h
        }

        func files(_ dir: String) -> [URL] {
            let d = root.appendingPathComponent(dir, isDirectory: true)
            let all = (try? FileManager.default.contentsOfDirectory(at: d, includingPropertiesForKeys: nil)) ?? []
            let sorted = all.sorted { $0.lastPathComponent < $1.lastPathComponent }
            let webp = sorted.filter { $0.pathExtension.lowercased() == "webp" }
            return webp.isEmpty ? sorted.filter { $0.pathExtension.lowercased() == "png" } : webp
        }

        for (name, raw) in clipInfo {
            let info = raw as? [String: Any] ?? [:]
            let talk = (info["talk"] as? Bool) ?? false
            let hasEdges = (info["edges"] as? Bool) ?? false
            var variants = [name]
            if talk { variants.append(name + "_open") }
            if hasEdges { variants += [name + "@in", name + "@out"] }
            for v in variants {
                let f = files(v)
                if !f.isEmpty { clips[v] = f }
            }
            guard clips[name] != nil else { continue }
            kind[name] = (info["kind"] as? String) ?? "groove"
            if talk, clips[name + "_open"] != nil { talking.insert(name) }
            if clips[name + "@in"] != nil, clips[name + "@out"] != nil { edges.insert(name) }
        }
        guard !kind.isEmpty, let first = clips.values.first?.first,
              let probe = Self.decode(first) else { return nil }
        frameSize = CGSize(width: probe.width, height: probe.height)

        func rect(_ v: Any?) -> CGRect? {
            guard let a = v as? [NSNumber], a.count == 4 else { return nil }
            return CGRect(x: a[0].doubleValue, y: a[1].doubleValue,
                          width: a[2].doubleValue - a[0].doubleValue, height: a[3].doubleValue - a[1].doubleValue)
        }
        func image(_ dir: String, _ key: String) -> CGImage? {
            for ext in ["webp", "png", "jpg"] {
                let u = root.appendingPathComponent(dir).appendingPathComponent("\(key).\(ext)")
                if FileManager.default.fileExists(atPath: u.path) { return Self.decode(u) }
            }
            return nil
        }
        func size(_ v: Any?) -> CGSize? {
            guard let a = v as? [NSNumber], a.count == 2 else { return nil }
            return CGSize(width: a[0].doubleValue, height: a[1].doubleValue)
        }

        if let d = m["stage"] as? [String: Any], let sz = size(d["size"]), let bg = image("stage", "bg") {
            let regions = d["regions"] as? [String: Any] ?? [:]
            let spots = (d["spots"] as? [[NSNumber]] ?? []).compactMap { p -> CGPoint? in
                p.count == 2 ? CGPoint(x: p[0].doubleValue, y: p[1].doubleValue) : nil
            }
            stage = StageInfo(size: sz, oy: (d["oy"] as? NSNumber)?.doubleValue ?? 0,
                              eq: rect(regions["eq"]), spots: spots, bg: bg)
        }
        if let d = m["desk"] as? [String: Any], let sz = size(d["size"]),
           let base = image("desk", "base"), let glow = image("desk", "glow") {
            var regions: [String: CGRect] = [:]
            for (k, v) in (d["regions"] as? [String: Any] ?? [:]) { if let r = rect(v) { regions[k] = r } }
            desk = DeskInfo(size: sz, regions: regions, base: base, glow: glow)
        }
    }

    func names(_ k: String) -> [String] { kind.filter { $0.value == k }.map(\.key).sorted() }

    /// Alle Varianten eines Clips, die tatsaechlich Frames haben.
    func variants(of name: String) -> [String] {
        [name, name + "_open", name + "@in", name + "@out"].filter { clips[$0] != nil }
    }

    // MARK: Frames

    private let lock = NSLock()
    private var cache: [String: (img: CGImage, tick: Int)] = [:]
    private var tick = 0
    private var bytes = 0
    private let budget = 360 * 1024 * 1024
    private let loader = DispatchQueue(label: "djqwen.baer.prefetch", qos: .utility)

    private static func decode(_ url: URL) -> CGImage? {
        guard let src = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
        return CGImageSourceCreateImageAtIndex(src, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
    }

    private func store(_ key: String, _ img: CGImage) {
        lock.lock(); defer { lock.unlock() }
        tick += 1
        if let old = cache[key] { bytes -= old.img.bytesPerRow * old.img.height }
        cache[key] = (img, tick)
        bytes += img.bytesPerRow * img.height
        while bytes > budget, let oldest = cache.min(by: { $0.value.tick < $1.value.tick }) {
            bytes -= oldest.value.img.bytesPerRow * oldest.value.img.height
            cache.removeValue(forKey: oldest.key)
        }
    }

    private func cached(_ key: String) -> CGImage? {
        lock.lock(); defer { lock.unlock() }
        guard var e = cache[key] else { return nil }
        tick += 1
        e.tick = tick
        cache[key] = e
        return e.img
    }

    func frame(_ variant: String, _ idx: Int) -> CGImage? {
        guard let urls = clips[variant], !urls.isEmpty else { return nil }
        let i = ((idx % urls.count) + urls.count) % urls.count
        let key = "\(variant)#\(i)"
        if let img = cached(key) { return img }
        guard let img = Self.decode(urls[i]) else { return nil }
        store(key, img)
        return img
    }

    /// Bild eines Loops nach `beats` Beats seit Clip-Start (positiv-modulo, wie Pack.frame_at).
    func frameAt(_ name: String, beats b: Double) -> CGImage? {
        guard let n = clips[name]?.count, n > 0 else { return nil }
        if n == 1 { return frame(name, 0) }
        let len = Double(beats)
        var m = b.truncatingRemainder(dividingBy: len)
        if m < 0 { m += len }
        return frame(name, min(n - 1, Int(m / len * Double(n))))
    }

    /// Ein-/Ausstieg ("in"/"out"), u = 0..1 ueber einen Beat.
    func edgeFrame(_ name: String, _ which: String, u: Double) -> CGImage? {
        let v = "\(name)@\(which)"
        guard let n = clips[v]?.count, n > 0 else { return nil }
        return frame(v, min(n - 1, max(0, Int(u * Double(n)))))
    }

    /// Dekodiert alle Frames der Varianten im Hintergrund (stoppt vor dem Speicherlimit).
    func prefetch(_ names: [String]) {
        let vs = names.flatMap { variants(of: $0) }
        loader.async { [weak self] in
            guard let self else { return }
            for v in vs {
                guard let urls = self.clips[v] else { continue }
                for i in urls.indices {
                    let key = "\(v)#\(i)"
                    if self.cached(key) != nil { continue }
                    self.lock.lock(); let full = self.bytes > Int(Double(self.budget) * 0.85); self.lock.unlock()
                    if full { return }
                    if let img = Self.decode(urls[i]) { self.store(key, img) }
                }
            }
        }
    }
}
