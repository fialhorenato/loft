import { Link } from "react-router";
import { ArrowDown, ArrowUp, CircleDot, FolderGit2, GitCommitHorizontal, GitPullRequest, Star } from "lucide-react";
import type { GithubInfo, Repo } from "../lib/api";
import { relTime } from "../lib/time";
import { projectHref } from "../lib/projectPage";
import { WeeklyBars } from "./Charts";

export function sum(a: number[]) {
  return a.reduce((x, y) => x + y, 0);
}

/** A project's branch and local changes, as chips: ahead in info, behind and modified in warn, clean in good. */
export function StatusChips({ r }: { r: Repo }) {
  const clean = r.staged + r.modified + r.untracked === 0;
  return (
    <div className="flex flex-wrap gap-1.5">
      <span className="chip">
        <GitCommitHorizontal className="size-3" /> {r.branch || "detached"}
      </span>
      {r.ahead > 0 && <span className="chip text-info"><ArrowUp className="size-3" />{r.ahead}</span>}
      {r.behind > 0 && <span className="chip text-warn"><ArrowDown className="size-3" />{r.behind}</span>}
      {clean ? (
        <span className="chip text-good">● clean</span>
      ) : (
        <>
          {r.staged > 0 && <span className="chip text-good">+{r.staged} staged</span>}
          {r.modified > 0 && <span className="chip text-warn">~{r.modified} modified</span>}
          {r.untracked > 0 && <span className="chip">?{r.untracked} untracked</span>}
        </>
      )}
      {r.stashes > 0 && <span className="chip">{r.stashes} stash</span>}
    </div>
  );
}

/** A project in the Projects grid: it opens the project's Project page. */
export function ProjectCard({ repo: r, gh, index }: { repo: Repo; gh?: GithubInfo; index: number }) {
  const last30 = sum(r.daily.slice(-30));
  return (
    <Link
      to={projectHref(r.name)}
      className="panel group flex animate-rise flex-col p-5 text-left transition hover:border-white/15 hover:bg-ink-800"
      style={{ animationDelay: `${Math.min(index, 12) * 35}ms` }}
    >
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <FolderGit2 className="size-4 text-fg-3" />
            <span className="truncate text-[16px] font-medium tracking-tight group-hover:text-accent">{r.name}</span>
          </div>
          <div className="mt-1 truncate font-mono text-[11px] text-fg-3">{r.github ?? r.remote ?? "local only"}</div>
        </div>
        {gh && !gh.error && (
          <div className="flex shrink-0 items-center gap-3 font-mono text-[11px] text-fg-2">
            <span className="flex items-center gap-1"><Star className="size-3" />{gh.stars}</span>
            <span className="flex items-center gap-1"><GitPullRequest className="size-3" />{gh.pulls.length}</span>
            <span className="flex items-center gap-1"><CircleDot className="size-3" />{gh.issues.length}</span>
          </div>
        )}
      </div>

      <div className="mt-4">
        <StatusChips r={r} />
      </div>

      <div className="mt-5">
        <div className="mb-1.5 flex items-baseline justify-between font-mono text-[10.5px] text-fg-3">
          <span>26 weeks</span>
          <span>
            <span className="text-fg-2">{last30}</span> {last30 === 1 ? "commit" : "commits"} · 30d
          </span>
        </div>
        <WeeklyBars daily={r.daily} height={40} />
      </div>

      <div className="mt-auto pt-4">
        {r.last_commit ? (
          <div className="flex items-center gap-2 border-t border-line pt-3 text-[12.5px]">
            <span className="truncate text-fg-2">{r.last_commit.subject}</span>
            <span className="ml-auto shrink-0 font-mono text-[11px] text-fg-3">{relTime(r.last_commit.timestamp)}</span>
          </div>
        ) : (
          <div className="border-t border-line pt-3 text-[12.5px] text-fg-3">{r.error ? <span className="text-bad">{r.error}</span> : "No commits yet"}</div>
        )}
      </div>
    </Link>
  );
}
