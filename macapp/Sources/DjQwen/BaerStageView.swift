import AppKit
import Combine
import SwiftUI

/// Holt das aktuelle Baer-Standbild von GET /baer.jpg im ~70-ms-Takt.
/// Es ist immer nur eine Anfrage offen; Spaetantworten zaehlen nicht, bei
/// 404/Fehler bleibt das letzte Bild stehen (nichts wird flackernd schwarz).
@MainActor
final class BaerFrameLoader: ObservableObject {
    @Published private(set) var image: NSImage?

    private var timer: Timer?
    private var inFlight = false
    private var generation = 0

    func start() {
        guard timer == nil else { return }
        fetch()
        let t = Timer(timeInterval: 0.07, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.fetch() }
        }
        RunLoop.main.add(t, forMode: .common)   // läuft auch waehrend Fenster-Tracking
        timer = t
    }

    func stop() {
        timer?.invalidate()
        timer = nil
        inFlight = false                        // naechstes Starten startet frei
    }

    private func fetch() {
        guard !inFlight else { return }
        inFlight = true
        generation += 1
        let generation = generation
        var req = URLRequest(url: DQ.base.appendingPathComponent("baer.jpg"),
                             timeoutInterval: 2)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        URLSession.shared.dataTask(with: req) { data, resp, _ in
            let code = (resp as? HTTPURLResponse)?.statusCode ?? 0
            let image = (code == 200) ? data.flatMap { NSImage(data: $0) } : nil
            DispatchQueue.main.async {
                self.inFlight = false
                guard generation == self.generation else { return }  // alt -> verwerfen
                if let image { self.image = image }                  // Fehler: altes Bild
            }
        }.resume()
    }
}

/// Now-Playing-Buehne fuer den tanzenden Baer-DJ: festes Seitenverhaeltnis
/// 448:560 wie die Kern-Aufloesung, abgerundete Ecken wie das Plattencover.
struct BaerStageView: View {
    private static let stageWidth: CGFloat = 112
    private static let stageHeight: CGFloat = 112 * 560.0 / 448.0   // = 140

    @StateObject private var frames = BaerFrameLoader()

    var body: some View {
        Group {
            if let img = frames.image {
                Image(nsImage: img).resizable().scaledToFill()
            } else if let url = Bundle.module.url(forResource: "CoverIcon", withExtension: "png"),
                      let img = NSImage(contentsOf: url) {
                Image(nsImage: img).resizable().scaledToFit().padding(18)   // noch kein Frame
            } else {
                Image(systemName: "paw.fill").resizable().scaledToFit()
                    .padding(30).foregroundStyle(.secondary)
            }
        }
        .frame(width: Self.stageWidth, height: Self.stageHeight)
        .background(Color(white: 0.16))
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12)
            .strokeBorder(Color.white.opacity(0.12), lineWidth: 1))
        .help("Baer-DJ-Buehne")
        .onAppear { frames.start() }
        .onDisappear { frames.stop() }
    }
}
