import Foundation

/// After Restart now: polls until Loft answers with no setting waiting for a restart. A poll that fails while Loft is
/// down only waits for the next one, so the wait ends as soon as Loft is back and leaves no error behind (#1064).
/// True once a poll returns nothing pending, false after `tries` polls.
@MainActor
public func waitForRestart(tries: Int = 60, every: Duration = .seconds(1),
                           poll: @MainActor () async throws -> [String]) async -> Bool {
    for _ in 0..<tries {
        try? await Task.sleep(for: every)
        if let pending = try? await poll(), pending.isEmpty { return true }
    }
    return false
}
