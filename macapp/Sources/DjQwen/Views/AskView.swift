import SwiftUI

/// „Frag DjQwen“: Chat mit dem DJ (POST /dj/ask, Antworten auch per Event `dj_message`).
struct AskView: View {
    @Environment(AppStore.self) private var store
    @State private var input = ""
    @FocusState private var inputFocused: Bool

    private let suggestions = [
        "Spiel was Entspanntes zum Kochen",
        "Was läuft gerade?",
        "Mach eine Playlist für den Sommerabend",
        "Mehr wie dieser Song",
        "Etwas leiser",
        "Stoppe in 30 Minuten",
    ]

    var body: some View {
        VStack(spacing: 0) {
            PageHeader("Frag DjQwen", subtitle: "Steuere die Musik in deinen Worten") {
                if !store.chat.isEmpty {
                    Button("Verlauf leeren") { store.clearChat() }.disabled(store.chatBusy)
                        .buttonStyle(.borderless)
                }
            }
            if store.health.llm.ok != true { llmNotice }
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 12) {
                        if store.chat.isEmpty {
                            emptyState
                        }
                        ForEach(store.chat) { msg in
                            ChatBubble(message: msg)
                                .id(msg.id)
                        }
                        if store.chatBusy {
                            HStack(spacing: 8) {
                                LoadingDots().scaleEffect(0.5).frame(width: 40, height: 16)
                                Text("DjQwen denkt nach …")
                                    .foregroundStyle(.secondary)
                            }
                            .id("busy")
                        }
                    }
                    .padding(.horizontal, Theme.pageInset)
                    .padding(.vertical, 16)
                    .frame(maxWidth: 820)
                    .frame(maxWidth: .infinity)
                }
                .onChange(of: store.chat.count) {
                    if let last = store.chat.last {
                        withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo(last.id, anchor: .bottom) }
                    }
                }
            }
            inputBar
        }
        .onAppear { inputFocused = true }
    }

    private var emptyState: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Sag DjQwen, was du hören willst. Er kann suchen, abspielen, anstellen und die Wiedergabe steuern.")
                .foregroundStyle(.secondary)
            FlowRow(items: suggestions) { s in
                Button(s) { send(s) }
                    .buttonStyle(SuggestionChipStyle())
            }
        }
        .padding(.vertical, 20)
    }

    /// Ohne KI antwortet nur der Regel-Parser des Kerns – das sagen wir vorher.
    private var llmNotice: some View {
        HStack(spacing: 10) {
            Image(systemName: "exclamationmark.triangle").foregroundStyle(.orange)
            Text((store.health.llm.ok == false ? "Die KI ist nicht erreichbar." : "Die KI ist nicht eingerichtet oder ihr Status unbekannt.")
                 + " Suche, Playlists und Wiedergabebefehle funktionieren auch ohne KI.")
                .font(.callout)
            Spacer()
            Button("KI-Einstellungen") { UIRouter.shared.settings(.llm, in: store) }
        }
        .padding(10)
        .glassSurface()
        .padding(.horizontal, Theme.pageInset)
    }

    private var inputBar: some View {
        HStack(spacing: 10) {
            TextField("Nachricht an DjQwen …", text: $input, axis: .vertical)
                .textFieldStyle(.plain)
                .font(.system(size: 14))
                .lineLimit(1...5)
                .focused($inputFocused)
                .onSubmit { send(input) }
            Button {
                send(input)
            } label: {
                Image(systemName: "arrow.up")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(.white)
                    .frame(width: 30, height: 30)
                    .background(Circle().fill(canSend ? Theme.accent : Color.primary.opacity(0.18)))
            }
            .buttonStyle(PressStyle(scale: 0.9))
            .disabled(!canSend)
            .keyboardShortcut(.return, modifiers: .command)
        }
        .padding(.leading, 18)
        .padding(.trailing, 8)
        .padding(.vertical, 8)
        .background(.regularMaterial.opacity(0.7), in: RoundedRectangle(cornerRadius: 24, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 24, style: .continuous)
            .strokeBorder(inputFocused ? Theme.accent.opacity(0.6) : Color.primary.opacity(0.10),
                          lineWidth: inputFocused ? 1.5 : 0.5))
        .animation(Theme.quick, value: inputFocused)
        .frame(maxWidth: 820)
        .padding(.horizontal, Theme.pageInset)
        .padding(.vertical, 14)
        .frame(maxWidth: .infinity)
    }

    private var canSend: Bool {
        !input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !store.chatBusy
    }

    private func send(_ text: String) {
        let clean = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, !store.chatBusy else { return }
        store.ask(clean)
        input = ""
    }
}

private struct ChatBubble: View {
    let message: ChatMessage

    var body: some View {
        HStack(alignment: .top) {
            if message.role == .user { Spacer(minLength: 60) }
            VStack(alignment: message.role == .user ? .trailing : .leading, spacing: 6) {
                if message.role == .assistant {
                    Label("DjQwen", systemImage: "music.mic")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(Theme.accent)
                }
                Text(message.text)
                    .font(.system(size: 14))
                    .textSelection(.enabled)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 9)
                    .foregroundStyle(message.role == .user ? Color.white : Color.primary)
                    .background(bubbleBackground, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                if !message.actions.isEmpty {
                    Text("Aufgerufene Aktionen")
                        .font(.caption2)
                        .foregroundStyle(.tertiary)
                }
                ForEach(Array(message.actions.enumerated()), id: \.offset) { _, action in
                    Label(action, systemImage: "bolt.fill")
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
            if message.role != .user { Spacer(minLength: 60) }
        }
    }

    private var bubbleBackground: AnyShapeStyle {
        switch message.role {
        case .user: return AnyShapeStyle(Theme.accentGradient)
        case .assistant: return AnyShapeStyle(Color.primary.opacity(0.09))
        case .system: return AnyShapeStyle(Color.orange.opacity(0.2))
        }
    }
}

/// Vorschlags-Chip: Kapsel mit Haarlinie, federt beim Druck.
struct SuggestionChipStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 12.5, weight: .medium))
            .padding(.horizontal, 14).padding(.vertical, 7)
            .background(Capsule().fill(Color.primary.opacity(configuration.isPressed ? 0.16 : 0.08)))
            .overlay(Capsule().strokeBorder(.primary.opacity(0.10), lineWidth: 0.5))
            .scaleEffect(configuration.isPressed ? 0.96 : 1)
            .animation(.spring(duration: 0.2, bounce: 0.3), value: configuration.isPressed)
    }
}

/// Einfache umbrechende Reihe (Layout-Protokoll, macOS 13+).
struct FlowRow<Item: Hashable, Content: View>: View {
    let items: [Item]
    @ViewBuilder let content: (Item) -> Content

    var body: some View {
        FlowLayout(spacing: 8) {
            ForEach(items, id: \.self) { item in content(item) }
        }
    }
}

struct FlowLayout: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        var x: CGFloat = 0
        var y: CGFloat = 0
        var rowHeight: CGFloat = 0
        var widest: CGFloat = 0
        for sub in subviews {
            let size = sub.sizeThatFits(.unspecified)
            if x > 0 && x + size.width > maxWidth {
                y += rowHeight + spacing
                x = 0
                rowHeight = 0
            }
            x += size.width + spacing
            widest = max(widest, x - spacing)
            rowHeight = max(rowHeight, size.height)
        }
        return CGSize(width: proposal.width ?? widest, height: y + rowHeight)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        var y = bounds.minY
        var rowHeight: CGFloat = 0
        for sub in subviews {
            let size = sub.sizeThatFits(.unspecified)
            if x > bounds.minX && x + size.width > bounds.maxX {
                y += rowHeight + spacing
                x = bounds.minX
                rowHeight = 0
            }
            sub.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
    }
}
