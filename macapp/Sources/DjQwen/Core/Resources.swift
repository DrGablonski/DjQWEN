import AppKit
import Foundation

/// Findet das SwiftPM-Ressourcen-Bundle robust – sowohl bei `swift run`
/// (Bundle neben dem Binary) als auch in DjQwen.app (Contents/Resources).
/// Bewusst NICHT `Bundle.module`: dessen Accessor sucht in .app-Bundles an der
/// falschen Stelle bzw. faellt auf den absoluten Build-Pfad zurueck.
enum AppResources {
    static let bundleName = "DjQwen_DjQwen.bundle"

    static let bundle: Bundle? = {
        var candidates: [URL] = []
        if let res = Bundle.main.resourceURL { candidates.append(res.appendingPathComponent(bundleName)) }
        candidates.append(Bundle.main.bundleURL.appendingPathComponent(bundleName))
        if let exe = Bundle.main.executableURL {
            candidates.append(exe.deletingLastPathComponent().appendingPathComponent(bundleName))
        }
        for url in candidates {
            if let b = Bundle(url: url) { return b }
        }
        return nil
    }()

    static func url(_ name: String, _ ext: String) -> URL? {
        if let u = bundle?.url(forResource: name, withExtension: ext) { return u }
        return Bundle.main.url(forResource: name, withExtension: ext)
    }

    static func image(_ name: String, _ ext: String = "png") -> NSImage? {
        guard let u = url(name, ext) else { return nil }
        return NSImage(contentsOf: u)
    }

    /// Menueleisten-Symbol (Template, 18 pt).
    @MainActor static let trayIcon: NSImage = {
        let img = image("TrayIcon") ?? NSImage(systemSymbolName: "music.note", accessibilityDescription: "DjQwen")
            ?? NSImage(size: NSSize(width: 18, height: 18))
        img.size = NSSize(width: 18, height: 18)
        img.isTemplate = true
        return img
    }()

    @MainActor static let coverPlaceholder: NSImage? = image("CoverIcon")
}
