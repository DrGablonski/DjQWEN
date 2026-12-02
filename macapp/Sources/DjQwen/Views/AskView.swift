import SwiftUI

/// „Frag DjQwen“: Chat mit dem DJ (POST /dj/ask, Antworten auch per Event `dj_message`).
struct AskView: View {
    @Environment(AppStore.self) private var store
    @State private var input = ""
    @FocusState private var inputFocused: Bool

    private let suggestions = [
        "Spiel was Entspanntes zum Kochen",
        "Mehr wie dieser Song",
        "Mach eine Playlist für den Sommerabend",
        "Was läuft da gerade?",
    ]

    var body: some View {
        VStack(spacing: 0) {
            PageHeader("Frag DjQwen", subtitle: "Steuere die Musik in deinen Worten") {
                if !store.chat.isEmpty {
                    Button("Verlauf leeren") { store.clearChat() }
                        .buttonStyle(.borderless)
                }
            }
            Divider()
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
                                ProgressView().controlSize(.small)
                                Text("DjQwen denkt nach …")
                                    .foregroundStyle(.secondary)
                            }
                            .id("busy")
                        }
                    }
                    .padding(20)
                }
                .onChange(of: store.chat.count) {
                    if let last = store.chat.last {
                        withAnimation(.easeOut(duration: 0.2)) { proxy.scrollTo(last.id, anchor: .bottom) }
                    }
                }
            }
            Divider()
            inputBar
        }
        .onAppear { inputFocused = true }
    }

    private var emptyState: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Sag DjQwen, was du hören willst – er sucht, stellt an und moderiert.")
                .foregroundStyle(.secondary)
            FlowRow(items: suggestions) { s in
                Button(s) { send(s) }
                    .buttonStyle(.bordered)
            }
            if store.health.llm.ok == false {
                Label("Das LLM ist gerade nicht erreichbar – DjQwen antwortet eingeschränkt.",
                      systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.orange)
            }
        }
        .padding(.vertical, 20)
    }

    private var inputBar: some View {
        HStack(spacing: 10) {
            TextField("Nachricht an DjQwen …", text: $input, axis: .vertical)
                .textFieldStyle(.plain)
                .lineLimit(1...5)
                .focused($inputFocused)
                .onSubmit { send(input) }
                .padding(10)
                .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            Button {
                send(input)
            } label: {
                Image(systemName: "arrow.up.circle.fill")
                    .font(.system(size: 26))
                    .foregroundStyle(Theme.accent)
            }
            .buttonStyle(.plain)
            .disabled(input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || store.chatBusy)
            .keyboardShortcut(.return, modifiers: .command)
        }
        .padding(14)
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
                    .textSelection(.enabled)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .foregroundStyle(message.role == .user ? Color.white : Color.primary)
                    .background(bubbleBackground, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                ForEach(message.actions, id: \.self) { action in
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
        case .assistant: return AnyShapeStyle(.quaternary)
        case .system: return AnyShapeStyle(Color.orange.opacity(0.2))
        }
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
