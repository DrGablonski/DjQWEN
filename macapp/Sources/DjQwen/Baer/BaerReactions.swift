import Observation
import SwiftUI

/// Antworten des Baeren auf Gesten der Nutzer (Gefaellt mir, Antippen).
@Observable
@MainActor
final class BaerReactions {
    static let shared = BaerReactions()

    private(set) var count = 0
    private(set) var date: Date?
    private(set) var symbol = "heart.fill"

    func wish() { react("music.note") }
    func like() { react("heart.fill") }
    func wave() { react("hand.wave.fill") }

    private func react(_ symbol: String) {
        self.symbol = symbol
        date = Date()
        count += 1
    }
}

/// Aufsteigende Symbole ueber der Buehne; bei reduzierter Bewegung nur kurz eingeblendet.
struct BaerReactionOverlay: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var shown = 0
    @State private var rising = false

    var body: some View {
        let reactions = BaerReactions.shared
        ZStack {
            if shown > 0 {
                ForEach(0..<5, id: \.self) { i in
                    Image(systemName: reactions.symbol)
                        .font(.system(size: 18 + CGFloat(i % 3) * 7))
                        .foregroundStyle(Theme.accent)
                        .shadow(color: .black.opacity(0.4), radius: 4)
                        .offset(x: CGFloat(i - 2) * 44,
                                y: reduceMotion ? 0 : (rising ? -110 - CGFloat(i % 2) * 40 : 30))
                        .opacity(rising && !reduceMotion ? 0 : 1)
                }
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task(id: reactions.count) {
            guard reactions.count > 0, let date = reactions.date, Date().timeIntervalSince(date) < 1 else { return }
            shown = reactions.count
            rising = false
            try? await Task.sleep(for: .milliseconds(30))
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 1.2)) { rising = true }
            try? await Task.sleep(for: .milliseconds(1300))
            if !Task.isCancelled { shown = 0 }
        }
    }
}
