import Foundation

/// Verhindert System-Ruhezustand waehrend der Wiedergabe (Bildschirm darf schlafen).
@MainActor
final class SleepBlocker {
    private var token: NSObjectProtocol?

    func setActive(_ active: Bool) {
        if active, token == nil {
            token = ProcessInfo.processInfo.beginActivity(
                options: [.idleSystemSleepDisabled, .userInitiated],
                reason: "DjQwen spielt Musik")
        } else if !active, let t = token {
            ProcessInfo.processInfo.endActivity(t)
            token = nil
        }
    }
}
