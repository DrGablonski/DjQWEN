import AppKit

/// Leertaste = Play/Pause im Hauptfenster – aber nur, wenn kein Textfeld oder
/// Knopf den Fokus hat (sonst koennte man in der Suche keine Leerzeichen tippen).
/// Ein Menue-Kurzbefehl ohne Modifier wuerde genau das kaputt machen.
@MainActor
final class KeyMonitor {
    private var monitor: Any?

    func install(onSpace: @escaping @MainActor () -> Void) {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            guard event.keyCode == 49,                               // Leertaste
                  event.modifierFlags.intersection(.deviceIndependentFlagsMask).isEmpty,
                  let window = event.window,
                  window.isKeyWindow,
                  !(window is NSPanel)                               // Menueleisten-Popover u. ae.
            else { return event }
            let responder = window.firstResponder
            if responder is NSText || responder is NSTextView || responder is NSButton
                || responder is NSTextField || responder is NSSegmentedControl {
                return event
            }
            // Einstellungsfenster: Leertaste gehoert den Schaltern dort.
            if window.identifier?.rawValue.localizedCaseInsensitiveContains("settings") == true {
                return event
            }
            MainActor.assumeIsolated { onSpace() }
            return nil
        }
    }

    func uninstall() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }
}
