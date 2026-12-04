import AppKit
import SwiftUI

/// Inhalt laeuft bis unter die (transparente) Titelleiste; die Ampel-Knoepfe bleiben sichtbar.
struct WindowChrome: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView {
        let v = NSView()
        DispatchQueue.main.async { Self.apply(v.window) }
        return v
    }

    func updateNSView(_ view: NSView, context: Context) {
        DispatchQueue.main.async { Self.apply(view.window) }
    }

    @MainActor
    private static func apply(_ window: NSWindow?) {
        guard let window else { return }
        window.styleMask.insert(.fullSizeContentView)
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.toolbar = nil
        window.backgroundColor = NSColor(red: 0.071, green: 0.071, blue: 0.071, alpha: 1)
    }
}
