import SwiftUI

/// Farben & Masse. Akzent = DjQwen-Pink (Logo); alles andere semantische
/// Systemfarben, damit hell UND dunkel sauber aussehen.
enum Theme {
    static let accent = Color(red: 1.0, green: 0.27, blue: 0.62)
    static let accentSecondary = Color(red: 0.55, green: 0.36, blue: 1.0)
    static let jellyfin = Color(red: 0.42, green: 0.36, blue: 0.95)
    static let youtube = Color(red: 0.93, green: 0.18, blue: 0.18)

    static let coverRadius: CGFloat = 8
    static let cardRadius: CGFloat = 14

    static var accentGradient: LinearGradient {
        LinearGradient(colors: [accent, accentSecondary], startPoint: .topLeading, endPoint: .bottomTrailing)
    }
}

/// Erscheinungsbild-Einstellung (Standard: dunkel).
enum AppearanceMode: String, CaseIterable, Identifiable {
    case dark, light, system
    var id: String { rawValue }

    var label: String {
        switch self {
        case .dark: return "Dunkel"
        case .light: return "Hell"
        case .system: return "Wie System"
        }
    }

    var colorScheme: ColorScheme? {
        switch self {
        case .dark: return .dark
        case .light: return .light
        case .system: return nil
        }
    }
}
