import LoftKit
import SwiftUI

/// New project, as the web's dialog: a name and the idea, then Loft makes the folder and hands it to the planner.
/// Loft (the default) proposes a team for it; a Lead starts its grill. Either way, their chat opens.
struct NewProjectView: View {
    @Environment(LoftStore.self) private var store
    @Environment(Router.self) private var router
    @Environment(\.dismiss) private var dismiss

    @State private var name = ""
    @State private var idea = ""
    @State private var planner = NewProject.guideId
    @State private var creating = false
    @State private var error: APIError?
    @FocusState private var nameFocused: Bool

    private var valid: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty && !idea.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        Form {
            Section {
                TextField("Name", text: $name)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .focused($nameFocused)
                    .accessibilityIdentifier("newProjectName")
                TextField("What is it, in a sentence?", text: $idea, axis: .vertical)
                    .lineLimit(3...8)
                    .accessibilityIdentifier("newProjectIdea")
            }
            Section {
                Picker("Who plans it", selection: $planner) {
                    ForEach(NewProject.planners(store.agents)) { Text($0.label).tag($0.id) }
                }
                .accessibilityIdentifier("newProjectPlanner")
            } footer: {
                Text(planner == NewProject.guideId
                     ? "Loft creates the folder, then proposes a team for it. Nothing more is made until you say yes."
                     : "Loft creates the folder, then the Lead starts asking. GitHub comes up in the first round.")
            }
        }
        .navigationTitle("New project")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
            ToolbarItem(placement: .confirmationAction) {
                Button("Create") { create() }
                    .disabled(!valid || creating || !store.canWrite)
                    .accessibilityIdentifier("newProjectCreate")
            }
        }
        .overlay { if creating { ProgressView().controlSize(.large) } }
        .interactiveDismissDisabled(creating)
        .onAppear { nameFocused = true }
        .errorAlert($error)
    }

    private func create() {
        creating = true
        Task {
            defer { creating = false }
            do {
                let c = try await store.createProject(name: name, idea: idea.trimmingCharacters(in: .whitespacesAndNewlines), plannerId: planner)
                dismiss()
                router.openChat(c.agentId)
            } catch {
                self.error = APIError.from(error)
            }
        }
    }
}
