import Foundation

/// A typed message's place in the queue (#665, #668, #743): still waiting for the agent's current run to end,
/// held for Loft's restart into an update (#1135), cancelled before the agent read it, or sent now into the run in progress.
/// Shown in the message's footer, before its time.
public enum QueueMark: Equatable, Sendable {
    case queued
    /// Queued and held for Loft's restart into a built update: no run takes it before then, so it can't be sent now.
    case held
    case cancelled
    case sentNow

    /// The mark on a message still waiting for the agent's current run to end.
    public static let queuedText = "Queued until this run ends"
    /// The mark on a queued message held for Loft's restart into its update (the web's wording).
    public static let heldText = "Waits for Loft to restart into its update"
    /// The mark on a message the user cancelled while it waited: the agent never read it.
    public static let cancelledText = "Cancelled, not sent to the agent"
    /// What a Cancel the run beat to the message says.
    public static let tooLateText = "The agent already took this message"
    /// The mark on a message Send now delivered into the run in progress.
    public static let sentNowText = "Sent now, into the run in progress"
    /// What a Send now the run can't take says: the message stays queued for the next run.
    public static let noInputText = "This run takes no more messages: it waits for the next one"

    /// `m`'s mark in `agent`'s chat: queued while the agent's `queued_messages` holds it (held when `held_messages`
    /// does too), cancelled or sent now once `meta.cancelled` or `meta.sent_now` says so, else none.
    public init?(_ m: ChatMessage, in agent: Agent) {
        if agent.queuedMessages?.contains(m.id) == true { self = agent.heldMessages?.contains(m.id) == true ? .held : .queued }
        else if m.isCancelled { self = .cancelled }
        else if m.isSentNow { self = .sentNow }
        else { return nil }
    }

    /// The message box after Copy to box on `m`: its text, after any draft.
    public static func copiedToBox(_ draft: String, _ m: ChatMessage) -> String {
        draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? m.displayContent : "\(draft)\n\n\(m.displayContent)"
    }
}

extension ChatMessage {
    /// Cancelled while it waited in the queue: the agent never read it (`meta.cancelled`).
    public var isCancelled: Bool { meta?["cancelled"] == .bool(true) }
    /// Delivered into the run in progress by Send now (`meta.sent_now`).
    public var isSentNow: Bool { meta?["sent_now"] == .bool(true) }
}
