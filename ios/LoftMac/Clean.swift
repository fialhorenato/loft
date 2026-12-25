import AppKit
import LoftKit
import SwiftUI

/// Settings › Disk › Check space: every agent's workspace items in one table, to filter, sort and tick what goes. A
/// main clone opens to its folders one level at a time; each clone's git is checked as the table shows, and again on a click; an idle agent's
/// leftover processes and Stop them sit before its first row. Delete selected shows each removal as it happens, then
/// the summary. Opened on a log, it shows that one.
struct CleanSheet: View {
    let start: CleanModel.Start
    @State var model: CleanModel
    /// After a clean, so the sizes behind refresh.
    var onCleaned: () async -> Void
    @Environment(LoftStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var sort: CleanSort = .size
    @State private var agentFilter = ""
    @State private var deletableOnly = false

    /// Every agent's rows the filters let through, sorted.
    private var shown: [CleanItem] {
        sortedClean((model.items ?? []).filter { (agentFilter.isEmpty || $0.agent == agentFilter) && (!deletableOnly || $0.canTick) }, by: sort, agentName: name)
    }
    /// The ticked rows shown, and the ticked folders opened inside them: a row a filter hides is never removed unseen.
    private var chosen: [CleanItem] { CleanItem.chosen(shown: shown, inside: model.inside, ticked: model.ticked) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(model.title).font(.title2.bold())
                if model.items == nil && model.log == nil { ProgressView().controlSize(.small) }
                Spacer()
            }
            if let error = model.error { Text(error.title).foregroundStyle(Theme.failureInk).accessibilityIdentifier("cleanError") }
            if let log = model.log {
                logView(log)
            } else if let items = model.items {
                picker(items)
            } else {
                Text("Measuring workspaces…").foregroundStyle(.secondary).frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .padding(20)
        .frame(width: 940, height: 620)
        .interactiveDismissDisabled(!model.canClose)
        .task { await model.begin(start) }
        .task(id: model.loads) { await model.checkOnOpen() }
    }

    private func name(_ id: String) -> String { model.name(id) }

    // MARK: - The table

    @ViewBuilder private func picker(_ items: [CleanItem]) -> some View {
        HStack(spacing: 12) {
            Picker("Agent", selection: $agentFilter) {
                Text("All agents").tag("")
                ForEach(Array(Set(items.map(\.agent))).sorted { name($0) < name($1) }, id: \.self) { Text(name($0)).tag($0) }
            }
            .frame(width: 220)
            Picker("Sort by", selection: $sort) {
                ForEach(CleanSort.allCases) { Text($0.rawValue).tag($0) }
            }
            .frame(width: 200)
            Toggle("Deletable only", isOn: $deletableOnly)
            Spacer()
        }
        List {
            if items.isEmpty { Text("Nothing in any workspace.").foregroundStyle(.secondary) }
            ForEach(Array(shown.enumerated()), id: \.element.id) { n, i in
                if !shown[..<n].contains(where: { $0.agent == i.agent }), let ps = model.left[i.agent], !ps.isEmpty, i.blocked != "Working" {
                    leftRunning(i.agent, ps)
                }
                rows([i], depth: 0)
            }
        }
        .listStyle(.bordered(alternatesRowBackgrounds: true))
        .accessibilityIdentifier("cleanTable")
        if !items.isEmpty {
            Text("Commands are the equivalent of each removal; Loft removes the paths itself.").font(.caption).foregroundStyle(.secondary)
        }
        HStack {
            let total = chosen.reduce(0) { $0 + $1.bytes }
            Text(chosen.isEmpty ? "Nothing selected" : "\(chosen.count) selected · \(bytesText(total))")
                .foregroundStyle(.secondary)
                .accessibilityIdentifier("cleanSummary")
            Spacer()
            copyButton(chosen.map { ($0.agent, $0.command) })
            Button("Close") { dismiss() }.keyboardShortcut(.cancelAction)
            Button("Delete selected", role: .destructive) { model.clean(chosen.map(\.path), then: onCleaned) }
                .buttonStyle(.accent)
                .disabled(chosen.isEmpty || !store.canWrite)
                .accessibilityIdentifier("cleanConfirm")
        }
    }

    /// What an idle agent left running, and Stop them.
    private func leftRunning(_ agent: String, _ ps: [LeftProcess]) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text("\(name(agent)): \(ps.count) process\(ps.count == 1 ? "" : "es") still running").fontWeight(.medium)
                Spacer()
                Button(model.stoppingId == agent ? "Stopping…" : "Stop them") { model.stopLeftRunning(agent) }
                .controlSize(.small)
                .disabled(model.stoppingId != nil || !store.canWrite)
                .accessibilityIdentifier("stop-\(agent)")
            }
            ForEach(ps) { p in
                HStack {
                    Text(p.command).font(.caption.monospaced()).lineLimit(1).truncationMode(.middle)
                    Spacer()
                    Text(p.ageText).font(.caption)
                }
                .foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("left-\(agent)")
    }

    private func rows(_ items: [CleanItem], depth: Int) -> AnyView {
        AnyView(ForEach(items) { i in
            row(i, depth: depth)
            if let sub = model.inside[i.path] {
                if let sub {
                    if sub.isEmpty {
                        Text("No folders inside.").font(.caption).foregroundStyle(.secondary).padding(.leading, CGFloat(depth + 1) * 18 + 40)
                    } else {
                        rows(sub, depth: depth + 1)
                    }
                } else {
                    ProgressView().controlSize(.small).padding(.leading, CGFloat(depth + 1) * 18 + 40)
                }
            }
        })
    }

    private func row(_ item: CleanItem, depth: Int) -> some View {
        let check = model.check(of: item.path)
        // A main clone found safe is deletable, as the preview leaves it without `defer`.
        let i = item.afterCheck(check)
        let status = i.status(checking: model.isChecking(i.path), check: check)
        return HStack(alignment: .top, spacing: 10) {
            Text(depth == 0 ? name(i.agent) : "").foregroundStyle(.secondary).frame(width: 130, alignment: .leading).lineLimit(1)
            HStack(alignment: .top, spacing: 6) {
                Toggle("", isOn: Binding(get: { model.ticked.contains(i.path) }, set: { model.tick(i.path, $0) }))
                    .toggleStyle(.checkbox)
                    .labelsHidden()
                    .disabled(!i.tickable(after: check) || model.log != nil)
                    .accessibilityLabel("Select \(name(i.agent)) \(i.rel)")
                    .accessibilityIdentifier("tick-\(i.rel)")
                if i.opens {
                    Button { model.open(i) } label: {
                        Image(systemName: "chevron.right").rotationEffect(.degrees(model.inside[i.path] != nil ? 90 : 0))
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(model.inside[i.path] != nil ? "Close \(i.name)" : "Open \(i.name)")
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(i.name).font(.body.monospaced()).lineLimit(1).truncationMode(.middle)
                    if model.ticked.contains(i.path), !i.warning.isEmpty, model.checks[i.path] == nil {
                        Text(i.warning).font(.caption).foregroundStyle(Theme.attentionInk)
                    }
                    if i.canCheck, depth == 0 { checkLine(i) }
                    if !i.note.isEmpty { Text(i.note).font(.caption).foregroundStyle(.secondary) }
                }
            }
            .padding(.leading, CGFloat(depth) * 18)
            .frame(maxWidth: .infinity, alignment: .leading)
            Text(i.typeText).foregroundStyle(.secondary).frame(width: 90, alignment: .leading)
            Text(bytesText(i.bytes)).monospacedDigit().frame(width: 80, alignment: .trailing)
            Text(i.changed.shortAgo).foregroundStyle(.secondary).frame(width: 70, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                // Locked is a warning; a clone not yet found safe (checking, unsafe, unknown) is neutral, as on the web.
                Text(status.text).foregroundStyle(status.locked ? Theme.attentionInk : i.tickable(after: check) ? Theme.working : Color.secondary).lineLimit(3)
                if !status.locked, !i.label.isEmpty { Text(i.label).font(.caption).foregroundStyle(.secondary) }
            }
            .frame(width: 180, alignment: .leading)
            .accessibilityIdentifier("status-\(i.rel)")
        }
        .font(.callout)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("cleanItem-\(i.rel)")
    }

    @ViewBuilder private func checkLine(_ i: CleanItem) -> some View {
        switch model.checks[i.path] {
        case .some(.none):
            HStack(spacing: 6) { ProgressView().controlSize(.mini); Text("Checking git…") }.font(.caption).foregroundStyle(.secondary)
        case .some(.some(let c)):
            Text(c.text).font(.caption)
                .foregroundStyle(c.state == "safe" ? Theme.working : c.state == "unsafe" ? Theme.attentionInk : Color.secondary)
                .accessibilityIdentifier("check-\(i.rel)")
            Button("Check again") { model.check(i) }.buttonStyle(.link).foregroundStyle(Theme.accent).font(.caption)
        case .none:
            Button("Check git") { model.check(i) }.buttonStyle(.link).foregroundStyle(Theme.accent).font(.caption).accessibilityIdentifier("checkButton-\(i.rel)")
        }
    }

    private func copyButton(_ items: [(agent: String, command: String)]) -> some View {
        Button(model.copied ? "Copied" : "Copy commands") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(commandsText(items.filter { !$0.command.isEmpty }, name: name) + "\n", forType: .string)
            model.copied = true
        }
        .disabled(items.allSatisfy { $0.command.isEmpty })
    }

    // MARK: - The log

    @ViewBuilder private func logView(_ log: CleanLog) -> some View {
        Text("\(log.running && !model.lost && log.lines.isEmpty ? "Removing…" : "Freed \(bytesText(log.freedBytes)) · \(log.removed) removed") · \(log.skipped.count) skipped\(log.failed > 0 ? " · \(log.failed) failed" : "")")
            .accessibilityIdentifier("cleanLogSummary")
        if model.lost {
            Label(CleanModel.lostText, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.attentionInk).accessibilityIdentifier("cleanLost")
        }
        List {
            ForEach(groupedByAgent(log.lines, \.agent), id: \.agent) { group in
                Section(name(group.agent)) {
                    ForEach(group.items) { l in
                        VStack(alignment: .leading, spacing: 2) {
                            Text(l.text).font(.callout.monospaced()).foregroundStyle(l.error == nil ? Color.primary : Theme.failureInk)
                            if !l.command.isEmpty { Text(l.command).font(.caption.monospaced()).foregroundStyle(.secondary) }
                        }
                        .textSelection(.enabled)
                    }
                }
            }
            if !log.running && log.lines.isEmpty { Text("Nothing was removed.").foregroundStyle(.secondary) }
            if !log.skipped.isEmpty {
                Section("Skipped") {
                    ForEach(Array(log.skipped.enumerated()), id: \.offset) { _, k in
                        HStack {
                            Text(name(k.agent)) + Text(k.rel.isEmpty ? "" : " / \(k.rel)").font(.callout.monospaced())
                            Spacer()
                            Text(k.reason).foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
        .listStyle(.bordered)
        HStack {
            copyButton(log.lines.map { ($0.agent, $0.command) })
            Spacer()
            Button(model.canClose ? "Done" : "Cleaning…") { dismiss() }
                .keyboardShortcut(.defaultAction)
                .disabled(!model.canClose)
                .accessibilityIdentifier("cleanDone")
        }
    }
}
