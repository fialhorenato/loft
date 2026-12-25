import LoftKit
import SwiftUI

/// "Suggested" replies, the options the agent listed or the on-device model's: dashed, so they read as suggestions
/// rather than actions. A tap fills in the reply; you send it.
struct SuggestedReplies: View {
    let replies: [String]
    let pick: (String) -> Void

    /// A long listed option is stacked one per row, full width, instead of a cut-off chip in a sideways row.
    static func stacks(_ replies: [String]) -> Bool { replies.contains { $0.count > 34 } }

    var body: some View {
        if Self.stacks(replies) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Suggested").font(.caption2).foregroundStyle(.secondary)
                // Scrolls only once the stack is taller than about 40% of the window (not the screen: iPad split view).
                ViewThatFits(in: .vertical) {
                    stack.fixedSize(horizontal: false, vertical: true)
                    ScrollView { stack }.frame(height: Self.maxStackHeight)
                }
                .frame(maxHeight: Self.maxStackHeight)
                .fixedSize(horizontal: false, vertical: true)
            }
        } else {
            HStack(spacing: 6) {
                Text("Suggested").font(.caption2).foregroundStyle(.secondary)
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(replies, id: \.self) { r in
                            button(r) {
                                Text(r).font(.footnote).lineLimit(2)
                                    .padding(.horizontal, 10).padding(.vertical, 5)
                                    .overlay(Capsule().strokeBorder(Theme.accent.opacity(0.5), style: Self.dash))
                            }
                        }
                    }
                }
            }
        }
    }

    private var stack: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(replies, id: \.self) { r in
                button(r) {
                    Text(r).font(.footnote).lineLimit(3).multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 12).padding(.vertical, 8)
                        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous)
                            .strokeBorder(Theme.accent.opacity(0.5), style: Self.dash))
                }
            }
        }
    }

    private func button(_ r: String, @ViewBuilder label: () -> some View) -> some View {
        Button { pick(r) } label: {
            label().frame(minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(Theme.accent)
        .accessibilityLabel("Suggested reply: \(r)")
        .accessibilityHint("Fills in the reply; you send it")
    }

    private static let dash = StrokeStyle(lineWidth: 1, dash: [4, 3])
    private static var maxStackHeight: CGFloat {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        let scene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
        return (scene?.keyWindow?.bounds.height ?? scene?.screen.bounds.height ?? 800) * 0.4
    }
}
