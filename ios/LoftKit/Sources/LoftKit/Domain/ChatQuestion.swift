import Foundation

/// An agent's `ask_user` question (spec #803), in its message's `meta.question`: 2–4 answers the chat shows as
/// buttons. A tap sends the label as the user's reply; the user's next message, tapped or typed, answers it.
public struct ChatQuestion: Codable, Hashable {
    public struct Option: Codable, Hashable {
        public var label: String
        public var recommended: Bool

        public init(label: String, recommended: Bool = false) {
            self.label = label
            self.recommended = recommended
        }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            label = try c.decode(String.self, forKey: .label)
            recommended = (try? c.decode(Bool.self, forKey: .recommended)) ?? false
        }
    }

    public var options: [Option]
    public var answered: Bool

    public init(options: [Option], answered: Bool = false) {
        self.options = options
        self.answered = answered
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        options = try c.decode([Option].self, forKey: .options)
        answered = (try? c.decode(Bool.self, forKey: .answered)) ?? false
    }

    /// How the buttons stand in `conversation`: answered once the server says so or the user has written since
    /// (before the server's update arrives), or while a reply waits in the outbox (`pending`, the agent's), and the
    /// option the user's reply chose, nil when they typed something else. A reply dropped from the outbox unsent, or
    /// taken back out of the queue, leaves the question open again; as on the server, one for other agents (opening
    /// with @-mentions) isn't a reply.
    public static func state(of question: ChatMessage, in conversation: [ChatMessage], pending: [PendingMessage] = []) -> (answered: Bool, chosen: String?) {
        guard let q = question.question else { return (false, nil) }
        let reply = conversation.first { $0.id > question.id && $0.role == "user" && $0.fromAgentName == nil && $0.kind == "text" && !$0.isCancelled && !$0.mentionsOnly }
        let said = (reply?.content ?? pending.first?.text)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let chosen = said.flatMap { s in q.options.first { $0.label.caseInsensitiveCompare(s) == .orderedSame }?.label }
        return (q.answered || reply != nil || !pending.isEmpty, chosen)
    }
}

extension ChatMessage {
    /// The `ask_user` question this message asks, with its answers; nil for any other message.
    public var question: ChatQuestion? {
        guard let q = meta?["question"], let data = try? JSONEncoder().encode(q),
              let d = try? JSONCoding.decoder.decode(ChatQuestion.self, from: data), d.options.count >= 2 else { return nil }
        return d
    }
}
