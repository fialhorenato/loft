import Foundation
import Observation

/// Settings › Disk's Clean, shared by the iPhone and Mac screens: every agent's items, what is ticked, the folders
/// opened inside them, each clone's git check, what idle agents left running, and the log of a clean. Only the views
/// are per platform.
@MainActor
@Observable
public final class CleanModel {
    public enum Start: Identifiable {
        case check
        case log(CleanLog)
        public var id: String {
            switch self {
            case .check: "check"
            case .log: "log"
            }
        }
    }

    @ObservationIgnored private let store: LoftStore
    /// Agent names by id; a deleted agent's workspace shows its id.
    @ObservationIgnored private let names: [String: String]
    public private(set) var items: [CleanItem]?
    public private(set) var ticked: Set<String> = []
    /// Folders listed inside opened items, by path; nil while loading.
    public private(set) var inside: [String: [CleanItem]?] = [:]
    public private(set) var log: CleanLog?
    public var error: APIError?
    public var copied = false
    /// The last poll of a log opened running failed: the sheet says so (`lostText`), and keeps trying.
    public private(set) var lost = false
    public static let lostText = "Loft stopped answering, so this log may not be up to date."
    /// Opened from View log: the sheet didn't start that run, so closing it stops nothing.
    public private(set) var viewing = false
    /// Done works, and the sheet can be swiped away, while viewing a log, or once a clean this sheet started has ended.
    public var canClose: Bool { viewing || log?.running != true }
    /// Check results by path; nil while checking. Each clone and worktree is checked once the list shows, 4 at a time,
    /// and can be ticked only once its check says safe.
    public private(set) var checks: [String: GitCheck?] = [:]
    /// What idle agents left running, by agent id, and the agent whose Stop them is working.
    public private(set) var left: [String: [LeftProcess]] = [:]
    public private(set) var stoppingId: String?
    /// Bumped by each load, so the checks run again even when the reloaded list is the same.
    public private(set) var loads = 0

    public init(store: LoftStore, names: [String: String]) {
        self.store = store
        self.names = names
    }

    public func name(_ id: String) -> String { names[id] ?? "Deleted agent \(id.prefix(8))" }

    public var title: String {
        guard let log else { return "Clean" }
        let t = log.title ?? (log.running ? "Cleaning…" : log.what.isEmpty ? "Clean" : log.what)
        // Lost: nothing says it's still going on.
        return lost && t.hasSuffix("…") ? String(t.dropLast()) : t
    }

    /// What the check of `path` found; nil while checking or not checked.
    public func check(of path: String) -> GitCheck? { checks[path] ?? nil }
    public func isChecking(_ path: String) -> Bool { checks[path] != nil && check(of: path) == nil }

    public func begin(_ start: Start) async {
        switch start {
        case .log(let l):
            log = l
            viewing = true
            await follow()
        case .check: await load()
        }
    }

    /// A log opened while its run goes on (Settings › Disk's View log): polls that run's log until it ends. A failed poll
    /// sets `lost` until one answers again. Ends with the sheet's task.
    func follow() async {
        while let l = log, l.running, !Task.isCancelled {
            try? await Task.sleep(for: .seconds(1))
            if Task.isCancelled { return }
            do {
                log = try await store.cleanLog(sweep: l.sweep)
                lost = false
            } catch { lost = true }
        }
    }

    /// Lists every agent's items; nothing is ticked.
    public func load() async {
        do {
            if store.info?.supports(.leftProcesses) == true { left = (try? await store.leftRunning()) ?? [:] }
            // Clones come unchecked ("Checking git…"); `checkOnOpen` checks each.
            items = CleanItem.unlockingToCheck(try await store.cleanPreview(agentId: nil))
            ticked = []
            // No result from before the reload stands: each row is checked again.
            checks = [:]
            loads += 1
        } catch { self.error = APIError.from(error) }
    }

    public func tick(_ path: String, _ on: Bool) {
        if on { ticked.insert(path) } else { ticked.remove(path) }
    }

    /// The list comes without git (`defer=1`): checks each clone and worktree it shows, 4 at a time, each row filling in as its result arrives.
    public func checkOnOpen() async {
        let todo = (items ?? []).filter(\.checksOnOpen)
        for i in todo { checks[i.path] = .some(nil) }
        await withTaskGroup(of: Void.self) { g in
            for (n, i) in todo.enumerated() {
                if n >= 4 { await g.next() }
                g.addTask { await self.runCheck(i) }
            }
        }
    }

    public func check(_ i: CleanItem) {
        Task { await runCheck(i) }
    }

    /// A check belongs to the list it started on: one a reload cancelled, or a Check tapped before the reload (an
    /// unstructured task the reload can't cancel), changes nothing, so an old safe result never unlocks a new row.
    func runCheck(_ i: CleanItem) async {
        let load = loads
        if Task.isCancelled { return }
        checks[i.path] = .some(nil)
        // Not deletable while it is checked again; a safe result leaves it for the user to tick (git-ignored files like
        // `.env` go with a clone).
        tick(i.path, false)
        let c: GitCheck
        do { c = try await store.cleanCheck(agentId: i.agent, rel: i.rel) } catch {
            c = GitCheck(state: "unknown", lines: ["Can't check: \(APIError.from(error).localizedDescription)"])
        }
        if Task.isCancelled || load != loads { return }
        checks[i.path] = .some(c)
        // A tick made while it was checked (a Mac that sends no `to_check` leaves it tickable) doesn't outlive a
        // result that isn't safe.
        if c.state != "safe" { tick(i.path, false) }
    }

    /// Opens a main clone or folder to its folders, or closes it.
    public func open(_ i: CleanItem) {
        if inside[i.path] != nil {
            inside[i.path] = nil
            return
        }
        inside[i.path] = .some(nil)
        Task {
            do { inside[i.path] = .some(try await store.cleanFolders(agentId: i.agent, rel: i.rel)) } catch {
                inside[i.path] = nil
                self.error = APIError.from(error)
            }
        }
    }

    /// Stops what an idle agent left running, then lists everything again.
    public func stopLeftRunning(_ agent: String) {
        stoppingId = agent
        Task {
            try? await store.stopLeftRunning(agentId: agent)
            await load()
            stoppingId = nil
        }
    }

    /// Removes `paths`; the log fills in as Loft removes each one.
    public func clean(_ paths: [String], then onCleaned: @escaping () async -> Void) {
        copied = false
        log = CleanLog(at: nil, what: "", title: "Cleaning…", running: true, lines: [], skipped: [], freedBytes: 0, removed: 0, failed: 0)
        Task {
            let poll = Task {
                while !Task.isCancelled {
                    try? await Task.sleep(for: .milliseconds(500))
                    // Its own run's log: the default answers a sweep going on once this clean has ended.
                    if let l = try? await store.cleanLog(sweep: false), l.running, !Task.isCancelled { log = l }
                }
            }
            defer { poll.cancel() }
            do {
                log = try await store.clean(agentId: nil, paths: paths)
                await onCleaned()
            } catch {
                log = nil
                self.error = APIError.from(error)
            }
        }
    }
}
