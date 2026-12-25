import LoftKit
import SwiftUI

/// A Loft issue a chat message links to (`/issues/<id>`, #798), as a card like the web's: its title, status, spec
/// or ticket, project, a spec's ticket count or a ticket's parent, and Start delivery on a spec waiting for one. A
/// tap opens the issue. An issue this phone can't find gets no card: its link stays a plain link.
struct IssueCard: View {
    @Environment(LoftStore.self) private var store
    let task: HBTask
    @State private var busy = false
    @State private var said: (ok: Bool, text: String)?
    /// Start delivery was tapped on a spec whose tickets wait on another spec: the warning shows in its place.
    @State private var warn = false

    private var isSpec: Bool { (task.labels ?? []).contains { $0.lowercased() == "spec" } }

    /// The spec's tickets, as the Specs list counts them, or the ticket's parent.
    private var relation: String? {
        if isSpec {
            // Its live Delivery (loaded for Start delivery) first: the Specs list's summaries may predate a start here.
            if let d = store.deliveries[task.id], let t = d.tickets, !t.isEmpty { return Self.progress(d.ticketsDone, t.count) }
            guard let p = SpecViews.progress(of: task, SpecViews.delivery(of: task, in: store.deliverySummaries), tasks: store.tasks), p.total > 0 else { return nil }
            return Self.progress(p.done, p.total)
        }
        return store.task(task.parentId).map { "Part of \($0.title)" }
    }

    /// "2 of 5 tickets done", as the web's card words it.
    static func progress(_ done: Int, _ total: Int) -> String { "\(done) of \(total) ticket\(total == 1 ? "" : "s") done" }

    /// A spec waiting for its Delivery: Start delivery shows until it started.
    private var waiting: Bool { task.isDeliverableSpec && store.deliveries[task.id]?.started != true }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            NavigationLink(value: TaskRoute(id: task.id)) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        Label(task.state.label, systemImage: task.state.symbol).foregroundStyle(task.state.color)
                        Text(isSpec ? "Spec" : "Ticket").foregroundStyle(.secondary)
                        if let n = task.github?.shortName { Text(n).foregroundStyle(.secondary) }
                    }
                    .font(.caption.weight(.semibold))
                    Text(task.title.isEmpty ? "Untitled" : task.title)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(.primary)
                        .multilineTextAlignment(.leading)
                    let facts = [task.project.isEmpty ? nil : task.project, relation].compactMap { $0 }
                    if !facts.isEmpty {
                        Text(facts.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityLabel("\(isSpec ? "Spec" : "Ticket"): \(task.title), \(task.state.label)\(relation.map { ", \($0)" } ?? "")")
            .accessibilityHint("Opens the issue")
            if waiting {
                if warn, let waits = store.deliveries[task.id]?.waitsOn, !waits.isEmpty {
                    StartWarning(waits: waits, onStart: { warn = false; start() }, onCancel: { warn = false },
                                 onStarted: { Task { try? await store.loadDelivery(task.id) } })
                        // In the message's row it would stay on one line, cutting off why it warns.
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    Button {
                        if store.deliveries[task.id]?.waitsOn?.isEmpty == false { warn = true; said = nil } else { start() }
                    } label: {
                        Label {
                            Text(busy ? "Starting delivery…" : "Start delivery")
                        } icon: {
                            if busy { ProgressView().controlSize(.mini) } else { Image(systemName: "play.fill") }
                        }
                    }
                    .buttonStyle(.accent)
                    .disabled(busy || !store.canWrite)
                    .accessibilityIdentifier("issueCardStart")
                }
            }
            if let said {
                Text(said.text).font(.footnote).foregroundStyle(said.ok ? Color.secondary : Theme.failureInk)
            }
        }
        .padding(12)
        .background(Theme.card, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        // A container: its own id would replace Start delivery's.
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("issueCard")
        .task(id: task.id) { if task.isDeliverableSpec { try? await store.loadDelivery(task.id) } }
    }

    private func start() {
        busy = true
        said = nil
        Task {
            do {
                said = try await store.deliveryAction(task.id, .start).map { (true, $0) }
            } catch {
                said = (false, APIError.from(error).localizedDescription)
            }
            busy = false
        }
    }
}
