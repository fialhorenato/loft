import XCTest
@testable import LoftKit

/// The Mac chat header and agents list: what they say, as the web's (the actions are in LoftTests' AgentHeaderActionsTests).
final class AgentHeaderTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 1_800_000_000)

    private func agent(interval: Int? = 30, next: TimeInterval? = 12 * 60, quiet: [QuietWindow]? = nil, session: String? = "s1",
                       ctx: Int? = 84_000) -> Agent {
        var a = Agent(id: "qa", name: "QA", status: "idle")
        a.intervalMinutes = interval
        a.nextRunAt = next.map { now.addingTimeInterval($0) }
        a.quietHours = quiet
        a.sessionId = session
        a.contextTokens = ctx
        return a
    }

    func testScheduleReadsLikeTheWeb() {
        XCTAssertEqual(AgentHeader.schedule(agent(), now: now), "every 30m · next in 12m")
        XCTAssertEqual(AgentHeader.schedule(agent(interval: 120, next: -3 * 3600), now: now), "every 2h · next: any moment")
        XCTAssertEqual(AgentHeader.schedule(agent(next: 0), now: now), "every 30m · next: any moment")
        XCTAssertEqual(AgentHeader.schedule(agent(next: 30), now: now), "every 30m · next: any moment")
        XCTAssertEqual(AgentHeader.schedule(agent(interval: 1440, next: nil), now: now), "every 1d")
        XCTAssertEqual(AgentHeader.schedule(agent(interval: 0), now: now), "manual")
        XCTAssertEqual(AgentHeader.schedule(agent(interval: nil), now: now), "manual")
    }

    func testWorkingHoursMarkTheScheduleCustomAndSayWhenItWorks() {
        let a = agent(quiet: [QuietWindow(days: [0, 1, 2, 3, 4], start: "22:00", end: "07:00"), QuietWindow(days: [5, 6], start: "00:00", end: "00:00")])
        XCTAssertEqual(AgentHeader.schedule(a, now: now), "every 30m · custom · next in 12m")
        XCTAssertEqual(AgentHeader.quietHours(a), "Works Mon–Fri 22:00–07:00; Sat, Sun all day")
        XCTAssertNil(AgentHeader.quietHours(agent()))
        XCTAssertEqual(AgentHeader.quietHours(agent(quiet: [QuietWindow(days: [], start: "00:00", end: "00:00")])), "Never wakes on its own")
        XCTAssertEqual(AgentHeader.days([0, 2, 3, 4]), "Mon, Wed–Fri")
        XCTAssertEqual(AgentHeader.days([0, 1, 2, 3, 4, 5, 6]), "Every day")
        XCTAssertEqual(AgentHeader.workingHours(agent(quiet: [QuietWindow(days: [0, 1, 2, 3, 4, 5, 6], start: "09:00", end: "17:00")])), "Every day 09:00–17:00")
        XCTAssertEqual(AgentHeader.quietHours(agent(quiet: [QuietWindow(days: [0, 1, 2, 3, 4, 5, 6], start: "09:00", end: "17:00")])), "Works every day 09:00–17:00")
        XCTAssertEqual(AgentHeader.workingHours(a), "Mon–Fri 22:00–07:00; Sat, Sun all day")
        XCTAssertNil(AgentHeader.workingHours(agent()))
        XCTAssertNil(AgentHeader.workingHours(agent(interval: 0, quiet: [QuietWindow(days: [0], start: "09:00", end: "17:00")])))
        XCTAssertNil(AgentHeader.workingHours(agent(quiet: [QuietWindow(days: [], start: "00:00", end: "00:00")])))
    }

    func testNeverWakesWhenNoWindowHasADay() {
        XCTAssertTrue(AgentHeader.neverWakes(agent(quiet: [QuietWindow(days: [], start: "00:00", end: "00:00")])))
        XCTAssertFalse(AgentHeader.neverWakes(agent(quiet: [QuietWindow(days: [0], start: "09:00", end: "17:00")])))
        XCTAssertFalse(AgentHeader.neverWakes(agent()))
    }

    func testNextWakeNamesTheDayWhenItIsNotToday() {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = TimeZone(identifier: "UTC")!
        let locale = Locale(identifier: "en_GB")
        let fri = cal.date(from: DateComponents(year: 2026, month: 11, day: 27, hour: 21, minute: 3))!
        func at(_ day: Int, _ hour: Int) -> Date { cal.date(from: DateComponents(year: 2026, month: day < 27 ? 12 : 11, day: day, hour: hour))! }
        func wake(_ d: Date) -> String { AgentHeader.nextWake(d, now: fri, calendar: cal, locale: locale) }
        XCTAssertEqual(wake(at(27, 22)), "22:00")
        XCTAssertEqual(wake(at(28, 9)), "Tomorrow 09:00")
        XCTAssertEqual(wake(at(30, 9)), "Mon 09:00")
        XCTAssertEqual(wake(at(4, 22)), "4 Dec 22:00")
        // Overdue: yesterday's wake-up shows its date, not "Tomorrow" or a weekday.
        XCTAssertEqual(wake(cal.date(from: DateComponents(year: 2026, month: 11, day: 26, hour: 9))!), "26 Nov 09:00")
        // Six days out is still this week's weekday; seven days out is the same weekday next week, so a date.
        XCTAssertEqual(wake(at(3, 9)), "Thu 09:00")
        XCTAssertEqual(wake(at(4, 9)), "4 Dec 09:00")
    }

    func testNextWakeUsesTheCalendarsTimeZone() {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = TimeZone(identifier: "America/Los_Angeles")!
        let locale = Locale(identifier: "en_GB")
        // Fri 27 Nov 21:03 in Los Angeles is already Saturday in UTC; 23:30 the same evening is still today there.
        let now = cal.date(from: DateComponents(year: 2026, month: 11, day: 27, hour: 21, minute: 3))!
        let tonight = cal.date(from: DateComponents(year: 2026, month: 11, day: 27, hour: 23, minute: 30))!
        let tomorrow = cal.date(from: DateComponents(year: 2026, month: 11, day: 28, hour: 1))!
        XCTAssertEqual(AgentHeader.nextWake(tonight, now: now, calendar: cal, locale: locale), "23:30")
        XCTAssertEqual(AgentHeader.nextWake(tomorrow, now: now, calendar: cal, locale: locale), "Tomorrow 01:00")
    }

    func testContextSize() {
        XCTAssertEqual(AgentHeader.context(agent()), "context 84k")
        XCTAssertEqual(AgentHeader.context(agent(ctx: nil)), "context —")
        XCTAssertEqual(AgentHeader.context(agent(session: nil, ctx: nil)), "no session")
        // An older server sends no Session id; a known size still means there is one.
        XCTAssertEqual(AgentHeader.context(agent(session: nil, ctx: 4200)), "context 4.2k")
        XCTAssertEqual(AgentHeader.tokens(950), "950")
        XCTAssertTrue(ContextWindow.warns(84_000))
        XCTAssertFalse(ContextWindow.warns(79_999))
    }

    func testTheListShowsTheSizeOnlyWithASession() {
        XCTAssertEqual(AgentHeader.listedContext(agent()), 84_000)
        XCTAssertNil(AgentHeader.listedContext(agent(session: nil, ctx: 84_000)))
        XCTAssertNil(AgentHeader.listedContext(agent(ctx: nil)))
    }
}
