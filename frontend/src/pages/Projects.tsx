import { useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { KeyRound, Plus, RefreshCw, Search } from "lucide-react";
import type { Repo } from "../lib/api";
import { cx } from "../lib/format";
import { Callout, ErrorLine } from "../components/Callout";
import { ActionButton } from "../components/ActionButton";
import { ProjectCard } from "../components/ProjectCard";
import { ElasticPill } from "../components/ElasticPill";
import { reposList, useRepos } from "../hooks/lists";
import { useInfo } from "../hooks/useOffered";
import { useGithubInfo, useRefresh } from "../hooks/useGithubInfo";
import { NewProjectDialog } from "./NewProjectDialog";
import { Count, PageHeader } from "../components/PageHeader";

type Sort = "activity" | "name" | "commits";

function lastActivity(r: Repo) {
  return r.last_commit?.timestamp ?? 0;
}

/** Every project in the projects folder, searchable and sorted; a card opens its Project page. */
export default function ProjectsPage() {
  const { items: repos, failed } = useRepos();
  const github = useGithubInfo();
  const { gh } = github;
  const info = useInfo();
  const { refreshing, refresh } = useRefresh(github);
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<Sort>("activity");
  const [creating, setCreating] = useState(false);
  // Focus goes back to the button that opened the dialog.
  const opener = useRef<HTMLButtonElement | null>(null);
  const openNew = (e: React.MouseEvent<HTMLButtonElement>) => {
    opener.current = e.currentTarget;
    setCreating(true);
  };
  const closeNew = () => {
    setCreating(false);
    requestAnimationFrame(() => opener.current?.focus());
  };

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    const rs = (repos ?? []).filter((r) => !q || r.name.toLowerCase().includes(q) || r.languages.some(([l]) => l.toLowerCase().includes(q)));
    return [...rs].sort((a, b) =>
      sort === "name" ? a.name.localeCompare(b.name) : sort === "commits" ? b.total_commits - a.total_commits : lastActivity(b) - lastActivity(a),
    );
  }, [repos, query, sort]);
  const ghErrors = Object.values(gh).filter((g) => g.error).length;

  return (
    <div className="motion-calm h-full overflow-y-auto">
      <div className="mx-auto max-w-[1600px] space-y-6 px-4 pb-8 sm:px-5">
        {/* The header keeps its own space under it: no gap after it. */}
        <div className="mb-0">
          <PageHeader
            title="Projects"
            counts={repos && <Count>{repos.length}</Count>}
            subtitle="Every repo in your projects folder, most active first. Open one for its Deliveries, pull requests and settings."
            actions={<>
              <label className="relative">
                <Search className="pointer-events-none absolute left-3 top-1/2 size-3.5 -translate-y-1/2 text-fg-3" />
                <input className="input w-56 rounded-full py-1.5 pl-8" placeholder="Filter by name or language" value={query} onChange={(e) => setQuery(e.target.value)} />
              </label>
              <div className="relative flex rounded-full border border-line bg-ink-900 p-0.5">
                <ElasticPill className="inset-y-0.5 bg-white/10" />
                {(["activity", "name", "commits"] as Sort[]).map((s) => (
                  <button
                    key={s}
                    type="button"
                    data-tab
                    aria-pressed={sort === s}
                    onClick={() => setSort(s)}
                    className={cx("hit-44 rounded-full px-3 py-1 text-[12px] capitalize", sort === s ? "text-fg" : "text-fg-3 hover:text-fg")}
                  >
                    {s}
                  </button>
                ))}
              </div>
              <ActionButton variant="secondary" icon={<RefreshCw className="size-3.5" />} pending={refreshing.busy} pendingLabel="Refreshing…" onClick={refresh}>
                Refresh
              </ActionButton>
              <button className="btn-primary" onClick={openNew} aria-label="New project">
                <Plus className="size-3.5" /> <span className="max-sm:hidden">New project</span>
              </button>
            </>}
          />
          <ErrorLine error={refreshing.error} className="-mt-3 text-right" />
        </div>

        {info && !info.github_token && ghErrors > 0 && (
          <Callout tone="warn" icon={<KeyRound />}>
            <span className="text-fg">GitHub data is limited.</span> {ghErrors} repo{ghErrors > 1 ? "s" : ""} couldn't be read,
            probably because they're private. Add a GitHub token in <Link to="/settings/accounts#github" className="text-accent underline decoration-accent/30 underline-offset-2">Settings</Link> to see
            their pull requests and issues.
          </Callout>
        )}

        {!repos && failed && <ErrorLine error={`Couldn't read the projects folder: ${failed}`} onRetry={() => reposList.reload()} />}
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 xl:grid-cols-3">
          {!repos && !failed && Array.from({ length: 6 }).map((_, i) => <div key={i} className="skeleton h-[230px] rounded-2xl" />)}
          {visible.map((r, i) => (
            <ProjectCard key={r.name} repo={r} gh={gh[r.name]} index={i} />
          ))}
        </div>
        {repos && repos.length > 0 && visible.length === 0 && <div className="py-8 text-center text-[13px] text-fg-3">No project matches “{query.trim()}”.</div>}
        {repos && repos.length === 0 && (
          <div className="panel flex flex-col items-center gap-4 p-10 text-center text-fg-2">
            <div>No git repositories found in {info?.projects_dir}.</div>
            <button className="btn-primary" onClick={openNew}>
              <Plus className="size-3.5" /> New project
            </button>
          </div>
        )}
      </div>

      {creating && <NewProjectDialog projectsDir={info?.projects_dir} onClose={closeNew} />}
    </div>
  );
}
