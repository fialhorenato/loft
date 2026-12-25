import LoftKit
import SwiftUI

/// An agent's `ask_user` answers (spec #803) under its question, in the grill round chips' look. A tap sends the
/// label as your reply; once you've replied, tapped or typed (sent or still in the outbox), they're disabled, with
/// the one you tapped checked.
struct QuestionButtons: View {
    @Environment(LoftStore.self) private var store
    @Environment(\.dynamicTypeSize) private var typeSize
    let question: ChatQuestion
    let answered: Bool
    let chosen: String?
    let answer: (String) -> Void

    var body: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(FlowLayout(spacing: 8))
        layout {
            ForEach(question.options, id: \.label) { o in
                let picked = chosen == o.label
                Button {
                    answer(o.label)
                } label: {
                    HStack(spacing: 6) {
                        if picked { Image(systemName: "checkmark").font(.caption.weight(.bold)) }
                        else if o.recommended { Image(systemName: "sparkles").font(.caption.weight(.bold)).accessibilityHidden(true) }
                        Text(o.label).multilineTextAlignment(.leading)
                    }
                    .font(o.recommended ? .subheadline.weight(.semibold) : .subheadline)
                    .foregroundStyle(picked ? Theme.onAccent : Theme.accent)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                    .frame(minHeight: 44)
                    .frame(maxWidth: typeSize.isAccessibilitySize ? .infinity : nil, alignment: .leading)
                    .background(picked ? Theme.accent : Theme.accent.opacity(o.recommended ? 0.2 : 0.12),
                                in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
                .buttonStyle(.plain)
                .opacity(answered && !picked ? 0.45 : 1)
                .disabled(answered || !store.canWrite)
                .accessibilityLabel(o.recommended ? "\(o.label), recommended" : o.label)
                .accessibilityValue(picked ? "Your answer" : "")
                .accessibilityHint(answered ? "" : "Answers with this")
                .accessibilityIdentifier("questionChoice-\(o.label)")
            }
        }
    }
}
