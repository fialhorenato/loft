import Foundation

/// New project (`POST /api/projects`), as the web's dialog: who plans it, and what Create sends back.
public enum NewProject {
    /// Loft's own agent (the backend's `setup::LOFT_ID`): the default planner, which sets up a new team for the project.
    public static let guideId = "loft"

    public struct Planner: Hashable, Identifiable {
        public let id: String
        public let label: String
    }

    /// "Who plans it", in order: Loft first (the default), then each Lead in team order with its group. Loft alone with no Lead.
    public static func planners(_ agents: [Agent]) -> [Planner] {
        let leads = agents.filter(\.isLead).map { l in
            let group = l.group?.trimmingCharacters(in: .whitespaces) ?? ""
            return Planner(id: l.id, label: group.isEmpty ? l.name : "\(l.name) · \(group)")
        }
        return [Planner(id: guideId, label: "Loft (sets up a new team)")] + leads
    }

    /// What Create answers: the project made, and the agent whose chat to open (Loft's, or the Lead's).
    public struct Created: Decodable, Hashable {
        public struct Project: Decodable, Hashable {
            public var name: String
            public var path: String
        }
        public var project: Project
        public var agentId: String

        public init(project: Project, agentId: String) {
            self.project = project
            self.agentId = agentId
        }
    }
}
