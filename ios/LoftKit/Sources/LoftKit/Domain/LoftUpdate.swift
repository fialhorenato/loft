import Foundation

/// `GET /api/update`: Loft's own auto-update, as Settings → Updates shows it. The same rules as the web's
/// frontend/src/lib/updateFrom.ts and restartButton.ts. `phase`, `current` and `running_agents` are always sent; the
/// optional fields are nil when an older server leaves them out.
public struct LoftUpdate: Decodable, Hashable {
    /// "disabled", "up_to_date", "waiting", "available", "updating", "restart", "error" or "blocked".
    public var phase: String
    public var current: String
    /// The branch Loft follows: Update from, else the checkout's; nil when detached.
    public var branch: String?
    public var latest: String?
    /// For "available": the full sha of `latest`, which Update to sends.
    public var latestSha: String?
    /// For "available": the subject line of the commit it offers.
    public var subject: String?
    /// Each new commit on `branch` waits for the Update click: it isn't origin's default branch.
    public var asks: Bool?
    public var defaultBranch: String?
    public var runningAgents: Int
    public var error: String?
    /// For "restart": why it hasn't happened. For "blocked": why the checkout can't update.
    public var why: String?
    /// For "restart": the sweep, clean or runs the restart waits for.
    public var beforeRestart: BeforeRestart?

    public struct BeforeRestart: Decodable, Hashable {
        /// "sweeping", "sweep", "clean" or "runs".
        public var what: String
    }

    public init(phase: String, current: String, branch: String? = nil, latest: String? = nil, latestSha: String? = nil,
                subject: String? = nil, asks: Bool? = nil, defaultBranch: String? = nil, runningAgents: Int = 0,
                error: String? = nil, why: String? = nil, beforeRestart: BeforeRestart? = nil) {
        (self.phase, self.current, self.branch, self.latest, self.latestSha, self.subject) = (phase, current, branch, latest, latestSha, subject)
        (self.asks, self.defaultBranch, self.runningAgents, self.error, self.why, self.beforeRestart) = (asks, defaultBranch, runningAgents, error, why, beforeRestart)
    }

    public enum Tone: Hashable { case good, waiting, offer, bad }

    /// The status as a tone, a label and the sentence behind it; nil when off, or for a phase this app doesn't know.
    public var view: (tone: Tone, label: String, title: String)? {
        let agents = "\(runningAgents) agent\(runningAgents == 1 ? "" : "s")"
        let from = branch.map { " from \($0)" } ?? ""
        let latest = latest ?? ""
        switch phase {
        case "up_to_date": return (.good, "up to date", "Running \(current)\(from), the latest commit.")
        case "waiting": return (.waiting, "update waiting for agents", "\(latest)\(from) is available. Installs once \(agents) finish.")
        case "available":
            return (.offer, "update available", "\(latest)\(from) is available\(subject.map { ": \($0)" } ?? ""). It installs only when you click Update to \(latest).")
        case "updating": return (.waiting, "updating…", "Building \(latest)\(from); loft restarts when done.")
        case "restart": return (.waiting, "restart to update", why ?? "A newer build is on disk than the one running.")
        case "error": return (.bad, "update failed", error ?? "Update failed.")
        case "blocked": return (.waiting, "can't update", why ?? "Loft's checkout can't be updated.")
        default: return nil
        }
    }

    /// "follows main · runs abc1234"; just the commit when it follows none (detached).
    public var runningOn: String {
        [branch.map { "follows \($0)" }, "runs \(current)"].compactMap { $0 }.joined(separator: " · ")
    }

    /// What a held restart waits for.
    public var held: String? {
        switch beforeRestart?.what {
        case "runs": "Waiting for \(runningAgents) run\(runningAgents == 1 ? "" : "s") to finish before restarting"
        case "sweeping": "Sweeping workspaces before the restart"
        case "sweep": "Waiting for a sweep before the restart"
        case "clean": "Waiting for a clean before the restart"
        default: nil
        }
    }

    /// Restart is off while agents run, and while one is under way (`busy`: its request is out, or it was sent and no
    /// poll has said how it went yet).
    public func restartDisabled(busy: Bool) -> Bool {
        busy || runningAgents > 0
    }

    /// Whether a status read that began at `readAt` ends "Restarting…" or "Updating…" whose request returned at
    /// `sentAt`: the status changed since `previous`, or it says the restart failed. A second failure with the same
    /// reason changes nothing (#1093), and the server answers the POST ~300 ms before its exec fails, so only a read
    /// that began a second after the request returned counts: one in flight at the click, or right after the POST,
    /// still holds the old status. Restart stays off until then, so a double click sends one restart.
    public func endsSent(after previous: LoftUpdate?, sentAt: Date, readAt: Date) -> Bool {
        guard readAt >= sentAt.addingTimeInterval(1) else { return false }
        return (phase, why, error) != (previous?.phase, previous?.why, previous?.error) || restartFailed
    }

    /// The restart was tried and didn't happen.
    public var restartFailed: Bool { why?.hasPrefix("restart failed") ?? false }

    /// `restartNote` is the server's reason a restart failed, shown in failure ink; not the running agents' note.
    public var restartNoteFails: Bool { restartFailed && restartNote == why }

    /// For "restart": why Restart is off, or why it didn't happen, as a caption under the row; nil when `held` says it.
    public var restartNote: String? {
        guard phase == "restart", held == nil else { return nil }
        if runningAgents > 0 { return "Restart is off while \(runningAgents == 1 ? "1 agent runs" : "\(runningAgents) agents run")." }
        return why
    }

    /// With Update from empty (`value`), the branch Loft stays on when it asks: each new commit there waits for a click.
    public func staysOn(_ value: String) -> String? {
        guard value.trimmingCharacters(in: .whitespaces).isEmpty, asks == true, let branch, let defaultBranch else { return nil }
        return "Loft stays on \(branch): pick \(defaultBranch) to go back. Each new commit on \(branch) waits for your click."
    }

    /// What Update from suggests. Any other branch of origin can be typed.
    public static let branches = ["main", "develop"]

    /// Shown before a switch is saved.
    public static let switchWarning = "Saving switches Loft to this branch: it rebuilds and restarts once no agent runs. An older branch may not read data a newer build wrote."

    /// Whether saving `value` switches Loft off the branch it follows now.
    public static func switches(_ value: String, following: String) -> Bool {
        let to = value.trimmingCharacters(in: .whitespaces)
        return !to.isEmpty && to != following
    }
}
