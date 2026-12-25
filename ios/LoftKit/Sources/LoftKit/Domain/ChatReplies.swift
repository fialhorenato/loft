import Foundation

/// Suggested replies under an agent's message that asks you something.
public enum ChatReplies {
    /// The message ends on a question: its last sentence, outside code, ends with a question mark ("Why did it
    /// fail? A missing key." answers its own question).
    public static func asksSomething(_ text: String) -> Bool {
        guard let last = paragraphs(text).last else { return false }
        return last.trimmingCharacters(in: CharacterSet(charactersIn: " *_)\"”'")).hasSuffix("?")
    }

    /// The text outside ``` code blocks.
    private static func prose(_ text: String) -> String {
        text.components(separatedBy: "```").enumerated().filter { $0.offset % 2 == 0 }.map(\.element).joined(separator: "\n")
    }

    private static func paragraphs(_ text: String) -> [String] {
        prose(text).components(separatedBy: "\n\n").map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
    }

    /// An agent's text message that ends on a question gets suggestions, unless it's an `ask_user` question: its own
    /// answers are the buttons under it (spec #803).
    public static func wanted(for m: ChatMessage) -> Bool {
        m.role == "assistant" && m.kind == "text" && m.question == nil && asksSomething(m.displayContent)
    }

    private static let yesNo: Set<String> = ["yes", "no", "yeah", "nope", "sim", "não", "nao"]

    /// The question offers a choice ("merge now or wait for QA?"), so a bare "yes" or "no" means nothing.
    public static func offersAChoice(_ text: String) -> Bool {
        let n = " " + VoiceText.normalize(text) + " "
        return n.contains(" or ") || n.contains(" ou ")
    }

    /// A numbered or bulleted list item's text, or nil: "2) Wait" → "Wait".
    private static func listItem(_ line: String) -> String? {
        let t = line.trimmingCharacters(in: .whitespaces)
        guard let r = t.range(of: #"^(?:\d+[.)]|[-*•])\s+"#, options: .regularExpression), r.upperBound < t.endIndex else { return nil }
        return String(t[r.upperBound...])
    }

    /// The question: the last paragraph, without a list it starts with ("1. Merge\n2. Wait\nWhich?" → "Which?").
    public static func question(_ text: String) -> String {
        let lines = (paragraphs(text).last ?? "").components(separatedBy: "\n")
        let start = (lines.lastIndex { listItem($0) != nil } ?? -1) + 1
        return lines[start...].map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }.joined(separator: " ")
    }

    /// The numbered or bulleted list right before the question, one option per top-level item ("**Merge now**" →
    /// "Merge now").
    public static func listedOptions(_ text: String) -> [String] {
        var lines = prose(text).components(separatedBy: "\n")
        while let l = lines.last, l.trimmingCharacters(in: .whitespaces).isEmpty { lines.removeLast() }
        var i = lines.count - 1
        // The question's own lines.
        while i >= 0, !lines[i].trimmingCharacters(in: .whitespaces).isEmpty, listItem(lines[i]) == nil { i -= 1 }
        var items: [String] = []
        while i >= 0 {
            let line = lines[i]
            i -= 1
            // A nested item or an item's second line belongs to the item above it.
            if line.trimmingCharacters(in: .whitespaces).isEmpty || line.hasPrefix("\t") || line.prefix(2).filter(\.isWhitespace).count == 2 { continue }
            guard let item = listItem(line) else { break }
            let clean = item.replacingOccurrences(of: #"\*\*|__|`"#, with: "", options: .regularExpression)
                .replacingOccurrences(of: #"\s+or$"#, with: "", options: [.regularExpression, .caseInsensitive])
                .replacingOccurrences(of: #"[\s,;.]+$"#, with: "", options: .regularExpression)
                .trimmingCharacters(in: .whitespaces)
            if !clean.isEmpty { items.insert(clean, at: 0) }
        }
        return items
    }

    /// Words a question asking for something other than yes or no starts with ("Which port?", "Qual porta?").
    private static let openWords: Set<String> = ["what", "which", "where", "when", "why", "how", "who", "whom", "whose", "qual", "quais", "quando", "onde", "porque", "como", "quem", "quanto", "quantos", "quantas", "que"]

    /// The question's last sentence starts like a yes/no question: not "what…", "which…", nor an either/or.
    public static func asksYesOrNo(_ q: String) -> Bool {
        if offersAChoice(q) { return false }
        let n = lastSentence(q)
        guard let first = n.split(separator: " ").first.map(String.init) else { return false }
        return !openWords.contains(first) && !n.hasPrefix("o que") && !n.hasPrefix("por que")
    }

    /// The question asks you to pick one of the listed options: its last sentence starts with "which" ("qual") or says
    /// "prefer" ("Which do you prefer?", "Qual preferes?"). An either/or names its own options, so it doesn't.
    public static func picksOne(_ q: String) -> Bool {
        let n = lastSentence(q)
        let first = n.split(separator: " ").first.map(String.init) ?? ""
        return ["which", "qual", "quais"].contains(first) || n.range(of: #"(^| )prefer(s|es|e)?( |$)"#, options: .regularExpression) != nil
    }

    /// The question's last sentence, normalized, without a leading "So,", "And", "OK," or "Then" ("So, which one?").
    private static func lastSentence(_ q: String) -> String {
        let s = q.replacingOccurrences(of: #"([.!?])\s+"#, with: "$1\n", options: .regularExpression).split(separator: "\n").last.map(String.init) ?? ""
        return VoiceText.normalize(s).replacingOccurrences(of: #"^(so|and|ok|okay|then) "#, with: "", options: .regularExpression)
    }

    /// The options the agent listed right before a question that picks one ("Which do you prefer?", "Merge now or
    /// wait?"): 2 to 6 of them, or none. "What do you think?" after a list of changes gets none. The web's answer card offers the same ones (`lib/answerCard.ts`).
    public static func listedReplies(_ text: String) -> [String] {
        let q = question(text)
        guard !asksYesOrNo(q), picksOne(q) else { return [] }
        let options = listedOptions(text)
        return (2...6).contains(options.count) ? options : []
    }

    /// The model's usable replies, minus a bare yes or no to an either/or question. Fewer than two: none shown.
    public static func shown(_ replies: [String], for text: String) -> [String] {
        let kept = offersAChoice(text) ? replies.filter { !yesNo.contains(VoiceText.normalize($0)) } : replies
        return kept.count >= 2 ? kept : []
    }
}
