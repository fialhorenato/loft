import { Navigate, Route, Routes, useParams } from "react-router";
import { useLiveConnection } from "./lib/events";
import { oldTasksTarget } from "./lib/oldTasks";
import HomePage from "./pages/Home";
import ProjectsPage from "./pages/Projects";
import ProjectPage from "./pages/ProjectPage";
import ProjectSettingsPage, { OldProjectSettings } from "./pages/ProjectSettings";
import AgentsPage from "./pages/agents/AgentsPage";
import SettingsPage, { OldSettings } from "./pages/Settings";
import LiveViewPage from "./pages/LiveView";
import CleanPage from "./pages/Clean";
import SimulatorPage from "./pages/Simulator";
import TasksPage from "./pages/Tasks";
import SavedPage from "./pages/Saved";
import NeedsYouPage from "./pages/NeedsYou";
import { UpdateBanner } from "./components/UpdateBanner";
import { Shortcuts } from "./components/Shortcuts";
import { Toaster } from "./components/FloatingBar";
import { Talk } from "./components/Talk";
import { VoiceSetup } from "./components/VoiceSetup";
import { TopBar } from "./components/TopBar";
import { interviewPath } from "./lib/interview";
import { useSimulatorPage } from "./hooks/useOffered";
import { PageHeader } from "./components/PageHeader";

/** `/issues/:project/:number` from the old Issues tab: the list, searched for `#number` in that project. */
function OldIssue() {
  const { project = "", number = "" } = useParams();
  return <Navigate to={`/issues?q=${encodeURIComponent(`#${number}`)}&project=${encodeURIComponent(project)}`} replace />;
}

function OldInterview() {
  const { id = "" } = useParams();
  return <Navigate to={interviewPath(id)} replace />;
}

function OldTask() {
  const { id } = useParams();
  return <Navigate to={oldTasksTarget(id, window.location.search)} replace />;
}

/** `/simulator`, also opened from a link: the Simulator where the server offers it, else a note that it's Mac-only. */
function SimulatorRoute() {
  const page = useSimulatorPage();
  if (page === "show") return <SimulatorPage />;
  if (page === "wait") return null;
  return (
    <div className="mx-auto max-w-3xl px-4">
      <PageHeader title="Simulator" subtitle="The iOS Simulator is a Mac-only feature: it shows here when Loft runs on a Mac." />
    </div>
  );
}

export default function App() {
  const live = useLiveConnection();
  return (
    <div className="flex h-full flex-col">
      <TopBar live={live} />
      <UpdateBanner live={live} />
      <Shortcuts />
      <Toaster />
      <Talk />
      <VoiceSetup />
      <main className="min-h-0 flex-1">
        <Routes>
          <Route path="/" element={<HomePage />} />
          <Route path="/stats" element={<HomePage />} />
          <Route path="/projects" element={<ProjectsPage />} />
          <Route path="/projects/:name" element={<ProjectPage />} />
          <Route path="/projects/:name/settings" element={<OldProjectSettings />} />
          <Route path="/projects/:name/settings/:page" element={<ProjectSettingsPage />} />
          <Route path="/agents" element={<AgentsPage />} />
          <Route path="/agents/:id" element={<AgentsPage />} />
          {/* The interview's old page, and the apps' deep links: now a modal over the chat. */}
          <Route path="/agents/:id/interview" element={<OldInterview />} />
          {/* The old GitHub Issues tab's links: each opens that issue, found in the list. */}
          <Route path="/issues" element={<TasksPage />} />
          <Route path="/issues/:id" element={<TasksPage />} />
          <Route path="/issues/:project/:number" element={<OldIssue />} />
          {/* Issues were once "tasks": old links keep working. */}
          <Route path="/tasks" element={<OldTask />} />
          <Route path="/tasks/:id" element={<OldTask />} />
          <Route path="/needs-you" element={<NeedsYouPage />} />
          <Route path="/saved" element={<SavedPage />} />
          <Route path="/saved/:id" element={<SavedPage />} />
          <Route path="/simulator" element={<SimulatorRoute />} />
          <Route path="/live" element={<LiveViewPage />} />
          <Route path="/settings" element={<OldSettings />} />
          <Route path="/settings/:page" element={<SettingsPage />} />
          <Route path="/settings/clean" element={<CleanPage />} />
          <Route path="/settings/mac/clean" element={<CleanPage />} />
        </Routes>
      </main>
    </div>
  );
}
