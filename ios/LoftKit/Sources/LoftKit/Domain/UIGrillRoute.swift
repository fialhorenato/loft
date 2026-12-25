import Foundation

/// The line `/grill-ui` adds to the chat it was typed in (`meta.ui_grill_route` on a notice): started on the team's
/// Designer, refused while that Designer is in another grill, or running here in a team with no Designer, with a button
/// asking lofty for one (`setup`, sent once; `sentAt` from this phone, another one or the web). As the web's lib/uiGrill.ts.
public struct UIGrillRoute: Codable, Hashable {
    public enum Outcome: String, Codable, Hashable {
        case started, busy
        case noDesigner = "no_designer"
    }
    public var outcome: Outcome
    public var agentId: String?
    public var agentName: String?
    public var topic: String
    /// The same shape as the end-of-planning card's team setup, sent by the same endpoint.
    public var setup: EndCard.Setup?

    public init(outcome: Outcome, agentId: String? = nil, agentName: String? = nil, topic: String, setup: EndCard.Setup? = nil) {
        self.outcome = outcome
        self.agentId = agentId
        self.agentName = agentName
        self.topic = topic
        self.setup = setup
    }

    /// What the composer shows under the box while `/grill-ui` waits for its topic.
    public static let hint = "Add what to design, like the PR card, or #N for a spec or ticket not started yet, then send."

    /// Whether `text` is `/grill-ui` picked from the menu (or sent alone) with no topic after it yet: the composer then
    /// shows `hint` in place of its usual line.
    public static func awaitsTopic(_ text: String) -> Bool {
        let parts = text.trimmingCharacters(in: .whitespacesAndNewlines).split(maxSplits: 1, whereSeparator: \.isWhitespace)
        return parts.count == 1 && parts[0].lowercased() == "/grill-ui" && text.last?.isWhitespace == true
    }

    /// What the line shows: its tone, the link to the Designer's (or, once the setup is sent, lofty's) chat, and the
    /// button while the setup isn't sent.
    public struct View: Equatable {
        public var warn: Bool
        public var link: (agentId: String, label: String)?
        public var offer: Bool

        public static func == (a: View, b: View) -> Bool {
            a.warn == b.warn && a.offer == b.offer && a.link?.agentId == b.link?.agentId && a.link?.label == b.link?.label
        }
    }

    public var view: View {
        if outcome == .noDesigner {
            let sent = setup?.sentAt != nil
            return View(warn: true, link: sent ? setup.map { ($0.agentId, "Sent to lofty · Open its chat") } : nil, offer: setup != nil && !sent)
        }
        return View(warn: outcome == .busy, link: agentId.map { ($0, "Open \(agentName ?? "the Designer")'s chat") }, offer: false)
    }
}

extension ChatMessage {
    /// The `/grill-ui` line, on a notice Loft added to the chat it was typed in.
    public var uiGrillRoute: UIGrillRoute? {
        guard kind == "notice", let r = meta?["ui_grill_route"], let data = try? JSONEncoder().encode(r) else { return nil }
        return try? JSONCoding.decoder.decode(UIGrillRoute.self, from: data)
    }
}

/// `POST /api/agents/{id}/ui-grill`'s answer: `busy` when the team's Designer is in another grill and nothing started;
/// `message` is the grill's start when it runs in this chat, `notice` the `/grill-ui` line in this chat.
public struct UIGrillStartResponse: Codable {
    public var ok: Bool
    public var duplicate: Bool? = nil
    public var busy: Bool? = nil
    public var agentId: String? = nil
    public var message: ChatMessage? = nil
    public var notice: ChatMessage? = nil

    public init(ok: Bool, duplicate: Bool? = nil, busy: Bool? = nil, agentId: String? = nil, message: ChatMessage? = nil, notice: ChatMessage? = nil) {
        self.ok = ok
        self.duplicate = duplicate
        self.busy = busy
        self.agentId = agentId
        self.message = message
        self.notice = notice
    }
}
