import SwiftUI

/// Dauerhafter Hinweis, wenn gerade keine Musik kommen kann – mit dem naechsten Schritt
/// zur Behebung. Ein Toast verschwindet zu schnell, die Statuspunkte erklaeren nichts.
struct PlaybackHint: View {
    @Environment(AppStore.self) private var store

    private struct Hint {
        let title: String
        let detail: String
        let action: String
        let run: @MainActor () -> Void
    }

    var body: some View {
        if let hint = currentHint {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: "speaker.slash.fill")
                    .foregroundStyle(.orange)
                    .font(.system(size: 18))
                VStack(alignment: .leading, spacing: 3) {
                    Text(hint.title).font(.headline)
                    Text(hint.detail)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                Button(hint.action) { hint.run() }
                    .controlSize(.small)
            }
            .padding(12)
            .glassSurface(radius: 12, fill: 0.08)
            .accessibilityElement(children: .combine)
        }
    }

    private var currentHint: Hint? {
        guard store.isOnline else { return nil }       // Kern aus: CoreGate erklaert das schon
        let h = store.health
        if h.audio.ok == false {
            let reason = h.audio.detail.isEmpty ? "Kein Audiogerät gefunden." : h.audio.detail
            return Hint(title: "Kein Ton möglich",
                        detail: reason + " Prüfe in den Systemeinstellungen unter „Ton“ die Ausgabe "
                            + "und starte danach den Kern neu.",
                        action: "Kern neu starten") { store.sidecar.restart() }
        }
        let starting = [h.jellyfin.detail, h.youtube.detail].contains("startet")
        let folder = UserDefaults.standard.string(forKey: "music.folder") ?? ""
        if !starting && folder.isEmpty && h.jellyfin.ok != true && h.youtube.ok != true {
            var detail = "Weder Jellyfin noch ein Musikordner ist eingerichtet"
            detail += h.youtube.ok == false && !h.youtube.detail.isEmpty
                ? ", und YouTube geht gerade nicht: \(h.youtube.detail)" : "."
            return Hint(title: "Keine Musikquelle verfügbar",
                        detail: detail + " Lege in der Einrichtung einen Ordner oder Jellyfin fest.",
                        action: "Einrichtung öffnen") { UIRouter.shared.sheet = .onboarding }
        }
        return nil
    }
}
