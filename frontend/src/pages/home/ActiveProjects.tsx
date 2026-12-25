import { useMemo, type CSSProperties } from "react";
import { Link } from "react-router";
import { FolderGit2 } from "lucide-react";
import { cx } from "../../lib/format";
import { relTimeShort } from "../../lib/time";
import { useRepos, reposList } from "../../hooks/lists";
import { useGithubInfo } from "../../hooks/useGithubInfo";
import { useNow } from "../../lib/useNow";
import { activeProjects, projectHref, type ActiveProject } from "../../lib/projectPage";
import type { DeliverySummary } from "../../lib/specViews";

/** The columns every row shares (each row is a subgrid of the list): name, Deliveries, PRs, local changes, last
 *  activity, the ›. Phones drop the PRs and the › (no hover there), set the facts smaller and size them to the
 *  widest one, so they fit and the name keeps the rest. */
const COLS =
  "grid grid-cols-[minmax(0,1fr)_6.5rem_3.5rem_6.5rem_2.5rem_0.75rem] gap-x-3 max-sm:grid-cols-[minmax(0,1fr)_auto_auto_auto] max-sm:gap-x-2";
const ROW = "col-span-full grid grid-cols-subgrid items-center";
/** A fact in mono: 12px, 11px on phones. */
const FACT = "whitespace-nowrap font-mono text-[12px] tabular-nums max-sm:text-[11px]";

/** Active projects: up to 6 projects with a Delivery under way, an open PR, local changes or a commit in the last 7
 *  days, the latest first; a row opens its Project page. Waits for the projects, their GitHub numbers and the
 *  Deliveries (`deliveries` is null until the Home has read them). */
export function ActiveProjects({ deliveries, className, style }: { deliveries: DeliverySummary[] | null; className?: string; style?: CSSProperties }) {
  const { items: repos, failed } = useRepos();
  const github = useGithubInfo();
  const now = useNow(60_000);
  const ready = !!repos && !!deliveries && !github.loading;
  const rows = useMemo(() => (ready ? activeProjects(repos, github.gh, deliveries, now) : []), [ready, repos, github.gh, deliveries, now]);
  const delay = parseInt(String(style?.animationDelay ?? 0)) || 0;
  return (
    <section className={cx("panel animate-rise overflow-hidden", className)} style={style} aria-label="Active projects">
      <div className="flex items-center justify-between gap-3 border-b border-line px-5 py-3.5">
        <h2 className="text-[16px] font-medium tracking-[-0.01em]">Active projects</h2>
        {repos && repos.length > 0 && (
          <Link to="/projects" className="btn-ghost -mr-2.5 text-[12.5px]">
            See all <span className="font-mono tabular-nums">{repos.length}</span> →
          </Link>
        )}
      </div>
      {!ready && !failed && (
        <div className="space-y-3 p-5" aria-busy="true" aria-label="Loading Active projects">
          {[0, 1, 2, 3].map((i) => <div key={i} className="skeleton h-8 rounded-lg" />)}
        </div>
      )}
      {!repos && failed && (
        <div className="flex flex-wrap items-center gap-3 px-5 py-5">
          <p className="min-w-0 flex-1 text-[13px] text-bad">Couldn't read the projects folder: {failed}</p>
          <button type="button" className="btn" onClick={() => reposList.reload()}>Try again</button>
        </div>
      )}
      {ready && rows.length === 0 && (
        <div className="flex flex-col items-center gap-1.5 px-5 py-10 text-center">
          <FolderGit2 className="pop-in mb-2 size-6 text-fg-2" aria-hidden />
          <p className="text-[13.5px] text-fg-2">No project moved in the last 7 days.</p>
          <p className="text-[12.5px] text-fg-3">Projects with a Delivery, an open PR, local changes or a recent commit show up here.</p>
        </div>
      )}
      {rows.length > 0 && (
        <ul className={cx(COLS, "divide-y divide-line")}>
          {rows.map((p, i) => (
            <Row key={p.name} p={p} now={now} style={{ animationDelay: `${delay + 120 + i * 35}ms` }} />
          ))}
        </ul>
      )}
    </section>
  );
}

/** A project's row: its name, then its Deliveries under way, open PRs, local changes and last activity, in mono. */
function Row({ p, now, style }: { p: ActiveProject; now: number; style: CSSProperties }) {
  const none = <span className="text-fg-3">—</span>;
  return (
    <li className={cx(ROW, "animate-rise")} style={style}>
      <Link to={projectHref(p.name)} className={cx(ROW, "group px-5 py-3.5 transition-colors hover:bg-white/[0.025]")}>
        <span className="truncate text-[14px] font-medium text-fg transition-colors group-hover:text-accent">{p.name}</span>
        <span className={cx(FACT, "text-right")}>
          {p.deliveries > 0 ? <span className="text-accent">{p.deliveries} {p.deliveries === 1 ? "Delivery" : "Deliveries"}</span> : none}
        </span>
        <span className={cx(FACT, "text-fg-2 max-sm:hidden")} title={p.prs === null ? "GitHub couldn't be read" : undefined}>
          {p.prs ? `${p.prs} PR${p.prs === 1 ? "" : "s"}` : none}
        </span>
        <span className={cx(FACT, p.changes > 0 ? "text-warn" : "text-good")}>
          {p.changes > 0 ? `~${p.changes} modified` : "clean"}
        </span>
        <span className="whitespace-nowrap text-right font-mono text-[11.5px] tabular-nums text-fg-3 max-sm:text-[11px]">{p.at ? relTimeShort(p.at, now) : "—"}</span>
        <span aria-hidden className="-translate-x-1 text-fg-3 opacity-0 max-sm:hidden transition duration-200 group-hover:translate-x-0 group-hover:text-accent group-hover:opacity-100">›</span>
      </Link>
    </li>
  );
}
