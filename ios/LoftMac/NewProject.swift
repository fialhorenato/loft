import LoftKit
import SwiftUI

/// New project, from Overview's toolbar, as the web's dialog: a name and the idea, then Loft makes the folder and
/// hands it to the planner. Loft (the default) proposes a team for it; a Lead starts its grill. Their chat opens.
struct NewProjectSheet: View {
    @Environment(LoftStore.self) private var store
    @Environment(MacNav.self) private var nav
    @Environment(\.dismiss) private var dismiss

    @State private var name = ""
    @State private var idea = ""
    @State private var planner = NewProject.guideId
    @State private var creating = false
    @State private var error: String?

    private var valid: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty && !idea.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                TextField("Name", text: $name)
                    .accessibilityIdentifier("newProjectName")
                TextField("The idea", text: $idea, prompt: Text("What is it, in a sentence?"), axis: .vertical)
                    .lineLimit(3...8)
                    .accessibilityIdentifier("newProjectIdea")
                Picker("Who plans it", selection: $planner) {
                    ForEach(NewProject.planners(store.agents)) { Text($0.label).tag($0.id) }
                }
                .accessibilityIdentifier("newProjectPlanner")
                if let error {
                    Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(Theme.failureInk)
                }
            }
            .formStyle(.grouped)
            HStack {
                Text(planner == NewProject.guideId
                     ? "Loft creates the folder, then proposes a team for it. Nothing more is made until you say yes."
                     : "Loft creates the folder, then the Lead starts asking. GitHub comes up in the first round.")
                    .font(.callout).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction).disabled(creating)
                Button(creating ? "Creating…" : "Create and start") { create() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!valid || creating || !store.canWrite)
                    .accessibilityIdentifier("newProjectCreate")
            }
            .padding([.horizontal, .bottom], 20)
        }
        .frame(width: 520)
        .navigationTitle("New project")
    }

    private func create() {
        creating = true
        error = nil
        Task {
            defer { creating = false }
            do {
                let c = try await store.createProject(name: name, idea: idea.trimmingCharacters(in: .whitespacesAndNewlines), plannerId: planner)
                dismiss()
                nav.openChat(c.agentId)
            } catch {
                self.error = APIError.from(error).title
            }
        }
    }
}
