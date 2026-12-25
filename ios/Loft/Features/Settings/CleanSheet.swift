import LoftKit
import SwiftUI

/// Settings › Disk's Clean, a full screen: every workspace's top-level items in one list with agent, type, size, last
/// change and status, sorted by size, agent or last change, to tick what goes; a main clone opens to its folders,
/// one level at a time. An idle agent's leftover processes and Stop them sit before its first row. Then each removal
/// as it happens and the summary. Opened on a log, it shows that one.
struct CleanSheet: View {
    let start: CleanModel.Start
    @State var model: CleanModel
    /// After a clean, so the sizes behind refresh.
    var onCleaned: () async -> Void
    @Environment(LoftStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var sort: CleanSort = .size
    /// What Delete selected removes: the ticked rows shown, never a folder under a parent closed since.
    private var chosen: [CleanItem] { CleanItem.chosen(shown: model.items ?? [], inside: model.inside, ticked: model.ticked) }

    var body: some View {
        NavigationStack {
            List {
                if let log = model.log {
                    logSections(log)
                } else if let items = model.items {
                    previewSections(items)
                } else {
                    ProgressView("Measuring workspaces…").frame(maxWidth: .infinity)
                }
            }
            .navigationTitle(model.title)
            // Large, so the agent's full name fits: inline, the Remove button squeezes it to "Clean Loft…".
            .navigationBarTitleDisplayMode(.large)
            .toolbar { toolbar }
        }
        .interactiveDismissDisabled(!model.canClose)
        .errorAlert($model.error)
        .task { await model.begin(start) }
        .task(id: model.loads) { await model.checkOnOpen() }
    }

    private func name(_ id: String) -> String { model.name(id) }
    private func bytes(_ n: Int64) -> String { bytesText(n) }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        if model.log != nil {
            ToolbarItem(placement: .confirmationAction) {
                Button("Done") { dismiss() }.disabled(!model.canClose)
            }
        } else {
            ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() } }
            ToolbarItem(placement: .confirmationAction) {
                Button("Delete selected", role: .destructive) { model.clean(chosen.map(\.path), then: onCleaned) }
                    .disabled(chosen.isEmpty)
                    .accessibilityIdentifier("cleanConfirm")
            }
        }
    }

    @ViewBuilder
    private func previewSections(_ items: [CleanItem]) -> some View {
        Section {
            let total = chosen.reduce(0) { $0 + $1.bytes }
            Text(chosen.isEmpty ? (items.isEmpty ? "Nothing in any workspace." : "Nothing selected") : "\(chosen.count) selected · \(bytes(total))")
                .foregroundStyle(.secondary)
                .accessibilityIdentifier("cleanSummary")
            Picker("Sort by", selection: $sort) {
                ForEach(CleanSort.allCases) { Text($0.rawValue).tag($0) }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("cleanSort")
        }
        let sorted = sortedClean(items, by: sort, agentName: name)
        Section {
            ForEach(Array(sorted.enumerated()), id: \.element.id) { n, i in
                if !sorted[..<n].contains(where: { $0.agent == i.agent }), let ps = model.left[i.agent], !ps.isEmpty, i.blocked != "Working" {
                    leftRunning(i.agent, ps)
                }
                rows([i], depth: 0)
            }
        }
        commandsSection(chosen.map { ($0.agent, $0.command) })
    }

    /// What an idle agent left running, and a button to stop it.
    private func leftRunning(_ agent: String, _ ps: [LeftProcess]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("\(name(agent)): \(ps.count) process\(ps.count == 1 ? "" : "es") still running").font(.subheadline).lineLimit(nil).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                Button(model.stoppingId == agent ? "Stopping…" : "Stop them") { model.stopLeftRunning(agent) }
                .buttonStyle(.bordered).controlSize(.small)
                .disabled(model.stoppingId != nil || !store.canWrite)
                .accessibilityIdentifier("stop-\(agent)")
            }
            ForEach(ps) { p in
                HStack(alignment: .firstTextBaseline) {
                    Text(p.command).font(.caption.monospaced()).lineLimit(2).truncationMode(.middle)
                    Spacer(minLength: 8)
                    Text(p.ageText).font(.caption).foregroundStyle(.secondary)
                }
                .foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("left-\(agent)")
    }

    /// The items at `depth`, each followed by its folders when opened.
    private func rows(_ items: [CleanItem], depth: Int) -> AnyView {
        AnyView(ForEach(items) { i in
            row(i, depth: depth)
            if let sub = model.inside[i.path] {
                if let sub {
                    if sub.isEmpty {
                        Text("No folders inside.").font(.footnote).foregroundStyle(.secondary).padding(.leading, CGFloat(depth + 1) * 16 + 28)
                    } else {
                        rows(sub, depth: depth + 1)
                    }
                } else {
                    ProgressView().frame(maxWidth: .infinity)
                }
            }
        })
    }

    private func row(_ item: CleanItem, depth: Int) -> some View {
        // A main clone found safe is deletable, as the preview leaves it without `defer`.
        let check = model.check(of: item.path)
        let i = item.afterCheck(check)
        let on = model.ticked.contains(i.path)
        return HStack(alignment: .top, spacing: 8) {
            if i.opens {
                Button { model.open(i) } label: {
                    Image(systemName: "chevron.right").rotationEffect(.degrees(model.inside[i.path] != nil ? 90 : 0)).frame(width: 18, height: 22)
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(model.inside[i.path] != nil ? "Close \(i.name)" : "Open \(i.name)")
            } else {
                Color.clear.frame(width: 18, height: 1)
            }
            Button { model.tick(i.path, !on) } label: {
                Image(systemName: on ? "checkmark.square.fill" : "square").font(.title3)
            }
            .buttonStyle(.borderless)
            .disabled(!i.tickable(after: check))
            .accessibilityLabel("Select \(i.rel)")
            .accessibilityValue(on ? "ticked" : "not ticked")
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline) {
                    Text(i.name).font(.subheadline.monospaced()).lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: 4)
                    Text(bytes(i.bytes)).font(.subheadline).monospacedDigit()
                }
                Text("\(depth == 0 ? name(i.agent) + " · " : "")\(i.typeText) · changed \(i.changed.formatted(.relative(presentation: .named)))")
                    .font(.caption).foregroundStyle(.secondary)
                let status = statusText(i)
                Text(status.text).font(.caption).foregroundStyle(status.color)
                    .accessibilityIdentifier("status-\(i.rel)")
                if !i.status.locked && !i.label.isEmpty { Text(i.label).font(.caption).foregroundStyle(.secondary) }
                if on && !i.warning.isEmpty && model.checks[i.path] == nil { Text(i.warning).font(.caption).foregroundStyle(Theme.attentionInk) }
                // Above the selectable `rm -rf` line, whose touch area reaches past its text into Check's 44 pt.
                if i.canCheck { checkLine(i).zIndex(1) }
                if !i.note.isEmpty { Text(i.note).font(.caption).foregroundStyle(.secondary) }
                let command = i.shownCommand(after: check)
                if !command.isEmpty { Text(command).font(.caption2.monospaced()).foregroundStyle(.secondary).textSelection(.enabled) }
            }
        }
        .padding(.leading, CGFloat(depth) * 16)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("cleanItem-\(i.rel)")
    }

    /// What the check found, unless the Status line above already says it.
    @ViewBuilder
    private func checkLine(_ i: CleanItem) -> some View {
        switch model.checks[i.path] {
        case .some(.none):
            if i.statusShowsCheck {
                ProgressView().controlSize(.mini)
            } else {
                HStack(spacing: 6) { ProgressView().controlSize(.mini); Text("Checking git…") }.font(.caption).foregroundStyle(.secondary)
            }
        case .some(.some(let c)):
            if !i.statusShowsCheck {
                Text(c.text).font(.caption)
                    .foregroundStyle(c.state == "safe" ? Color.green : c.state == "unsafe" ? Theme.attentionInk : Color.secondary)
                    .accessibilityIdentifier("check-\(i.rel)")
            }
            checkButton("Check again", i)
        case .none:
            checkButton("Check", i)
        }
    }

    /// A 44 pt tall tap target, whatever the caption's size.
    private func checkButton(_ title: String, _ i: CleanItem) -> some View {
        Button { model.check(i) } label: {
            Text(title).font(.caption).frame(minWidth: 44, minHeight: 44, alignment: .leading).contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityIdentifier("checkButton-\(i.rel)")
    }

    /// The Status line; a clone or worktree is deletable only once its check said safe.
    private func statusText(_ i: CleanItem) -> (text: String, color: Color) {
        let check = model.check(of: i.path)
        let s = i.status(checking: model.isChecking(i.path), check: check)
        // Locked is a warning; a clone not yet found safe (checking, unsafe, unknown) is neutral, as on the web.
        if s.locked { return (s.text, Theme.attentionInk) }
        return (s.text, i.tickable(after: check) ? .green : .secondary)
    }

    /// The equivalent commands, labelled as such, with "Copy commands".
    @ViewBuilder
    private func commandsSection(_ items: [(agent: String, command: String)]) -> some View {
        if !items.isEmpty {
            Section {
                Button(model.copied ? "Copied" : "Copy commands") {
                    UIPasteboard.general.string = commandsText(items, name: name)
                    model.copied = true
                }
                .accessibilityIdentifier("copyCommands")
            } footer: {
                Text("Commands are the equivalent of each removal; your Mac removes the paths itself.")
            }
        }
    }

    @ViewBuilder
    private func logSections(_ log: CleanLog) -> some View {
        Section {
            Text("\(log.running && !model.lost && log.lines.isEmpty ? "Removing…" : "Freed \(bytes(log.freedBytes)) · \(log.removed) removed") · \(log.skipped.count) skipped\(log.failed > 0 ? " · \(log.failed) failed" : "")")
                .accessibilityIdentifier("cleanSummary")
            if model.lost {
                Label(CleanModel.lostText, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.attentionInk).accessibilityIdentifier("cleanLost")
            }
            if let at = log.at, !log.running {
                Text(at.formatted(date: .abbreviated, time: .shortened)).foregroundStyle(.secondary)
            }
        }
        ForEach(groupedByAgent(log.lines, \.agent), id: \.agent) { group in
            Section(name(group.agent)) {
                ForEach(group.items) { l in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(l.text)
                            .font(.caption.monospaced())
                            .foregroundStyle(l.error == nil ? Color.primary : Theme.failure)
                        if !l.command.isEmpty {
                            Text(l.command).font(.caption2.monospaced()).foregroundStyle(.secondary)
                        }
                    }
                    .textSelection(.enabled)
                }
            }
        }
        if !log.running && log.lines.isEmpty {
            Text("Nothing was removed.").foregroundStyle(.secondary)
        }
        if !log.running { commandsSection(log.lines.filter { !$0.command.isEmpty }.map { ($0.agent, $0.command) }) }
        skippedSection(log.skipped)
    }

    @ViewBuilder
    private func skippedSection(_ skipped: [CleanSkip]) -> some View {
        if !skipped.isEmpty {
            Section("Skipped") {
                ForEach(Array(skipped.enumerated()), id: \.offset) { _, k in
                    LabeledContent {
                        Text(k.reason)
                    } label: {
                        Text(name(k.agent))
                        if !k.rel.isEmpty { Text(k.rel).font(.caption.monospaced()) }
                    }
                }
            }
        }
    }
}
