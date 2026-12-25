import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Link, Navigate, useLocation, useParams } from "react-router";
import { GitPullRequest, Package, Users, Wrench, type LucideIcon } from "lucide-react";
import { api, TEAM_SETTINGS, type ProjectActions, type ProjectBranches, type ProjectMergeMethods, type ProjectSetting, type ProjectSettingsView } from "../lib/api";
import { SettingsCard } from "../components/SettingsCard";
import { SettingsNav } from "../components/SettingsNav";
import { Count, PageHeader } from "../components/PageHeader";
import { LoftFlowCard } from "../components/LoftFlowCard";
import { HelpHint } from "../components/HelpHint";
import { Switch } from "../components/Toggle";
import { ElasticPill } from "../components/ElasticPill";
import { ErrorLine } from "../components/Callout";
import { useRepos } from "../hooks/lists";
import { errorText, useAction } from "../lib/useAction";
import { cx } from "../lib/format";
import { Meter } from "../components/Meter";
import { fmtDateTime, relTime } from "../lib/time";
import { monthName, percentText, planLabel, usageLine, usagePercent, usageTone } from "../lib/includedUsage";
import { PROJECT_SETTINGS_PAGES, projectHref, projectSettingsHref, type ProjectSettingsPageId } from "../lib/projectPage";

const ICONS: Record<ProjectSettingsPageId, LucideIcon> = { delivery: Package, team: Users, github: GitPullRequest, build: Wrench };
type Page = (typeof PROJECT_SETTINGS_PAGES)[number];
type Plain = Exclude<ProjectSetting, { kind: "reviewers" }>;
type Saved = (v: ProjectSettingsView) => void;

/** `/projects/:name/settings/:page`: one of the four pages of a project's Project settings, opened from the Settings
 *  button on its Project page. A page it doesn't know opens Delivery. */
export default function ProjectSettingsPage() {
  const { name = "", page: id } = useParams();
  const page = PROJECT_SETTINGS_PAGES.find((p) => p.id === id);
  const slug = useRepos().items?.find((r) => r.name === name)?.github;
  // The route keeps its scroller across pages: another page opens at its top, unless a #card link scrolls to the card.
  const scroller = useRef<HTMLDivElement>(null);
  const { hash } = useLocation();
  useLayoutEffect(() => {
    if (!hash && scroller.current) scroller.current.scrollTop = 0;
  }, [page?.id]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!page) return <Navigate to={projectSettingsHref(name)} replace />;
  return (
    <div ref={scroller} className="motion-calm h-full overflow-y-auto">
      <div className="mx-auto max-w-[1600px] px-4 pb-28 sm:px-5">
        <PageHeader
          back={{ to: projectHref(name), label: name }}
          title="Project settings"
          counts={slug && <Count>{slug}</Count>}
          subtitle="How Loft works on this project: its Deliveries, reviewers, GitHub and build."
        />
        <div className="grid max-w-[1100px] grid-cols-1 items-start gap-8 max-md:gap-4 md:grid-cols-[210px_minmax(0,1fr)] xl:max-w-[1482px]">
          <SettingsNav label="Project settings" items={PROJECT_SETTINGS_PAGES.map((p) => ({ to: projectSettingsHref(name, p.id), label: p.label, icon: ICONS[p.id] }))} />
          <section className="min-w-0" aria-labelledby="project-settings-page">
            <h2 id="project-settings-page" className="text-[16px] font-medium tracking-[-0.01em]">{page.label}</h2>
            <p className="mt-0.5 text-[13px] text-fg-2">{page.about}</p>
            <div className="mt-3.5">
              <ProjectSettings key={name} project={name} page={page} />
            </div>
          </section>
        </div>
      </div>
    </div>
  );
}

/** `/projects/:name/settings`, once the Project page's Settings tab: Project settings' first page. */
export function OldProjectSettings() {
  return <Navigate to={projectSettingsHref(useParams().name ?? "")} replace />;
}

/** One page's settings: each a row that starts at Loft's default and says who changed it and when. The LoftFlow takes
 *  the Ticket reviewers' place (they only shape its default); the team defaults share a panel with "Apply to the team now". */
export function ProjectSettings({ project, page }: { project: string; page: Page }) {
  const [view, setView] = useState<ProjectSettingsView | null>(null);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    setView(null);
    setErr(null);
    api.projectSettings(project).then(setView).catch((e) => setErr(errorText(e)));
  }, [project]);

  const keys: readonly string[] = page.keys;
  const shown = (view?.settings ?? []).filter((s) => keys.includes(s.key)).sort((a, b) => keys.indexOf(a.key) - keys.indexOf(b.key));
  const plain = shown.filter((s): s is Plain => s.kind !== "reviewers" && !TEAM_SETTINGS.includes(s.key));
  const team = shown.filter((s) => TEAM_SETTINGS.includes(s.key));
  return (
    // The column is 858 wide; at xl the LoftFlow's card may grow to 1240, for its graph beside its panel.
    <div className="space-y-4 xl:[&>:not([data-wide])]:max-w-[858px]">
      {err && <ErrorLine error={err} />}
      {!view && !err && <div className="skeleton h-60 rounded-2xl" />}
      {plain.length > 0 && (
        <Rows>
          {plain.map((s) => <SettingRow key={s.key} project={project} setting={s} onSaved={setView} />)}
        </Rows>
      )}
      {shown.some((s) => s.kind === "reviewers") && <LoftFlowCard project={project} />}
      {team.length > 0 && <TeamPanel project={project} settings={team} onSaved={setView} />}
      {view && page.id === "github" && <ActionsMinutes project={project} />}
    </div>
  );
}

/** A panel of setting rows, with a title and what they're about when given. */
function Rows({ title, about, children }: { title?: string; about?: string; children: ReactNode }) {
  return (
    <section className="panel">
      {title && (
        <header className="border-b border-line px-5 pb-4 pt-5 max-md:px-4">
          <h3 className="text-[16px] font-medium tracking-[-0.01em]">{title}</h3>
          {about && <p className="mt-1 text-[12.5px] text-fg-3">{about}</p>}
        </header>
      )}
      <div className="divide-y divide-line">{children}</div>
    </section>
  );
}

/** One setting as a row: its name (the long explanation behind (?)), one line for the current choice, and on the right
 *  its control over who set it. `notes` are lines under the choice, like a read that failed. Below 768px it stacks. */
function Row({ setting: s, line, notes, error, control }: { setting: ProjectSetting; line: string; notes?: ReactNode; error?: string | null; control: ReactNode }) {
  return (
    <div className="grid grid-cols-1 items-center gap-x-6 gap-y-2.5 px-5 py-4 max-md:px-4 max-md:py-3.5 md:grid-cols-[minmax(0,1fr)_auto]">
      <div className="min-w-0">
        <div className="flex items-center gap-2">
          <span className="text-[13.5px] text-fg">{label(s)}</span>
          {line !== s.help && <HelpHint label={label(s)}>{s.help}</HelpHint>}
        </div>
        <p className="mt-px text-[12.5px] text-fg-3">{line}</p>
        {notes}
        {error && <p role="alert" className="mt-1 text-[12.5px] text-bad [overflow-wrap:anywhere]">{error}</p>}
      </div>
      <div className="grid min-w-0 grid-cols-1 justify-items-end gap-1.5 max-md:justify-items-start">
        {control}
        <SetBy setting={s} />
      </div>
    </div>
  );
}

/** A setting's name in its row: a team default drops "Team", which its panel says. */
const label = (s: ProjectSetting) => (TEAM_SETTINGS.includes(s.key) ? s.label.replace(/^Team (\w)/, (_, c: string) => c.toUpperCase()) : s.label);

/** The first sentence of a setting's help: the line of a setting with no choices to describe. */
export const firstSentence = (help: string) => help.match(/^.*?[.!?](?=\s|$)/)?.[0] ?? help;

/** "Loft's default" for a setting never changed, else who set it and when: "Set by you 12d ago". A long agent name
 *  wraps, aligned with the control, rather than widening the control's column. */
export function SetBy({ setting: s }: { setting: ProjectSetting }) {
  if (!s.changed) return <p className="font-mono text-[11px] text-fg-3">Loft's default</p>;
  return (
    <p className="max-w-48 text-right font-mono text-[11px] text-fg-2 [overflow-wrap:anywhere] max-md:max-w-full max-md:text-left">
      Set by {s.changed.agent ? s.changed.agent.name : "you"} <span title={fmtDateTime(s.changed.at)}>{relTime(s.changed.at)}</span>
    </p>
  );
}

/** One setting, by kind: a branch is a select of the repo's branches, a number a segmented range or a field, the merge
 *  method the repo's allowed methods, and a choice a switch (Off / On), a segmented control (two choices) or a select. */
function SettingRow({ project, setting: s, onSaved }: { project: string; setting: Plain; onSaved: Saved }) {
  const save = useAction();
  const choose = (value: string | number) => {
    if (value === s.value) return;
    save.run(async () => onSaved(await api.setProjectSetting(project, s.key, value)));
  };
  if (s.kind === "branch") return <BranchRow project={project} setting={s} busy={save.busy} error={save.error} onChoose={choose} />;
  if (s.kind === "merge_method") return <MergeMethodRow project={project} setting={s} busy={save.busy} error={save.error} onChoose={choose} />;
  if (s.kind === "number") return <Row setting={s} line={firstSentence(s.help)} error={save.error} control={<NumberPicker setting={s} busy={save.busy} onChoose={choose} />} />;
  const values = s.choices.map((c) => c.value).sort().join();
  const control =
    values === "off,on" ? (
      <Switch on={s.value === "on"} aria-label={s.label} className="hit-44" disabled={save.busy} onChange={(on) => choose(on ? "on" : "off")} />
    ) : s.choices.length === 2 ? (
      <Segmented label={s.label} options={s.choices} value={s.value} busy={save.busy} onChoose={choose} />
    ) : (
      <Select label={s.label} options={s.choices} value={s.value} busy={save.busy} onChoose={choose} />
    );
  return <Row setting={s} line={chosenHelp(s, s.value)} error={save.error} control={control} />;
}

const chosenHelp = (s: ProjectSetting, value: string) => s.choices.find((c) => c.value === value)?.help ?? firstSentence(s.help);

/** A `segmented` control of a few short choices, the chosen one under the elastic pill; it breathes while it saves. */
function Segmented<T extends string | number>({ label, options, value, busy, onChoose }: { label: string; options: { value: T; label: string }[]; value: T; busy: boolean; onChoose: (v: T) => void }) {
  return (
    <div role="group" aria-label={label} aria-busy={busy} className="relative inline-flex max-w-full rounded-full border border-line bg-ink-900 p-0.5">
      <ElasticPill className={cx("inset-y-0.5 bg-white/10", busy && "animate-breathe")} />
      {options.map((o) => (
        <button
          key={o.value}
          type="button"
          data-tab
          aria-pressed={o.value === value}
          disabled={busy}
          onClick={() => onChoose(o.value)}
          className={cx("hit-44 whitespace-nowrap rounded-full px-3 py-1 text-[12.5px] tabular-nums transition-colors max-md:min-w-11", o.value === value ? "text-fg" : "text-fg-3 hover:text-fg")}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** A select of a setting's choices, in mono like the other values. */
function Select({ label, options, value, busy, onChoose, children }: { label: string; options: { value: string; label: string }[]; value: string; busy: boolean; onChoose: (v: string) => void; children?: ReactNode }) {
  return (
    <select aria-label={label} value={value} disabled={busy} onChange={(e) => onChoose(e.target.value)} className="input w-auto min-w-0 max-w-64 py-1.5 max-md:max-w-full font-mono text-[12.5px] disabled:opacity-60">
      {children}
      {options.map((o) => (
        <option key={o.value} value={o.value}>{o.label}</option>
      ))}
    </select>
  );
}

/** The merge methods as the segmented control names them. */
const MERGE_SHORT: Record<string, string> = { squash: "Squash", merge: "Merge commit", rebase: "Rebase" };

/** The merge method: only the methods the repo allows on GitHub, the one Merge uses marked (squash, or else one it
 *  allows, when the repo stopped allowing the saved one). When GitHub can't be read, every method, with why. */
function MergeMethodRow({ project, setting: s, busy, error, onChoose }: { project: string; setting: ProjectSetting & { kind: "choice" | "branch" | "merge_method" }; busy: boolean; error: string | null; onChoose: (v: string) => void }) {
  const [repo, setRepo] = useState<ProjectMergeMethods | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    setErr(null);
    api.projectMergeMethods(project).then(setRepo).catch((e) => setErr(errorText(e)));
  }, [project, s.value]);
  const allowed = repo?.allowed ?? [];
  const choices = (err ? s.choices : s.choices.filter((c) => allowed.includes(c.value))).map((c) => ({ value: c.value, label: MERGE_SHORT[c.value] ?? c.label }));
  const value = err || !repo ? s.value : repo.method;
  const name = (v: string) => s.choices.find((c) => c.value === v)?.label ?? v;
  return (
    <Row
      setting={s}
      line={chosenHelp(s, value)}
      error={error}
      notes={
        <>
          {!repo && !err && <p className="mt-1 text-[11.5px] text-fg-3">Reading the merge methods the repo allows on GitHub…</p>}
          {repo && value !== s.value && <p className="mt-1 text-[11.5px] text-warn">{repo.repo} doesn't allow {name(s.value)} now, so Merge uses {name(value)}.</p>}
          {err && <p role="alert" className="mt-1 text-[12.5px] text-bad [overflow-wrap:anywhere]">Couldn't read which merge methods the repo allows: {err}</p>}
        </>
      }
      control={repo || err ? <Segmented label={s.label} options={choices} value={value} busy={busy} onChoose={onChoose} /> : <div className="skeleton h-8 w-56 rounded-full" />}
    />
  );
}

/** A branch setting: the repo's branches on GitHub, the empty choice standing for its default branch. A saved branch
 *  GitHub no longer lists stays in the list, so the picker never shows a value it doesn't have. */
function BranchRow({ project, setting: s, busy, error, onChoose }: { project: string; setting: Plain; busy: boolean; error: string | null; onChoose: (v: string) => void }) {
  const [list, setList] = useState<ProjectBranches | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    setList(null);
    setErr(null);
    api.projectBranches(project).then(setList).catch((e) => setErr(errorText(e)));
  }, [project]);
  const value = String(s.value);
  const names = list ? list.branches : [];
  const shown = value && !names.includes(value) ? [value, ...names] : names;
  return (
    <Row
      setting={s}
      line={firstSentence(s.help)}
      error={error}
      notes={
        <>
          {!list && !err && <p className="mt-1 text-[11.5px] text-fg-3">Reading the branches on GitHub…</p>}
          {err && <p role="alert" className="mt-1 text-[12.5px] text-bad [overflow-wrap:anywhere]">{err}</p>}
        </>
      }
      control={
        <Select label={s.label} options={shown.filter((b) => b !== list?.default_branch || b === value).map((b) => ({ value: b, label: b }))} value={value} busy={busy || !list} onChoose={onChoose}>
          <option value="">{list ? `${list.default_branch} (default branch)` : "The default branch"}</option>
        </Select>
      }
    />
  );
}

/** A number setting: a short range (like rounds, 1 to 5) is a segmented control, a long one (like minutes) a field
 *  saved on Enter or when it loses focus. */
function NumberPicker({ setting: s, busy, onChoose }: { setting: ProjectSetting & { kind: "number" }; busy: boolean; onChoose: (v: number) => void }) {
  const [draft, setDraft] = useState(String(s.value));
  useEffect(() => setDraft(String(s.value)), [s.value]);
  if (s.max - s.min < 10) {
    const all = Array.from({ length: s.max - s.min + 1 }, (_, i) => ({ value: s.min + i, label: String(s.min + i) }));
    return <Segmented label={s.label} options={all} value={s.value} busy={busy} onChoose={onChoose} />;
  }
  // A whole number in range, like the API takes: a decimal is put back like an out-of-range value.
  const n = Number(draft);
  const valid = draft.trim() !== "" && Number.isInteger(n) && n >= s.min && n <= s.max;
  const commit = () => (valid ? onChoose(n) : setDraft(String(s.value)));
  return (
    <label className="flex items-center gap-2 text-[13px] text-fg-2" title={`From ${s.min} to ${s.max}`}>
      <input
        className="input w-16 py-1.5 text-center font-mono text-[12.5px] tabular-nums"
        type="number"
        aria-label={s.label}
        min={s.min}
        max={s.max}
        step={1}
        value={draft}
        disabled={busy}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => e.key === "Enter" && commit()}
      />
      {s.unit}
    </label>
  );
}

/** The team defaults in one panel: the model, effort and subagent model new agents of the project start on, each a
 *  select, and "Apply to the team now", which gives them to the agents the team has. Each agent stays editable. */
function TeamPanel({ project, settings, onSaved }: { project: string; settings: ProjectSetting[]; onSaved: Saved }) {
  const save = useAction();
  const apply = useAction();
  const [applied, setApplied] = useState<{ id: string; name: string }[] | null>(null);
  const [saving, setSaving] = useState<string | null>(null);
  const choose = (s: ProjectSetting, value: string) => {
    if (value === s.value) return;
    setApplied(null);
    setSaving(s.key);
    save.run(async () => onSaved(await api.setProjectSetting(project, s.key, value)));
  };
  const set = settings.some((s) => s.value !== "");
  return (
    <Rows title="Team model" about="What new agents of the project start on. Each agent stays editable on its own.">
      {settings.map((s) => (
        <Row
          key={s.key}
          setting={s}
          line={chosenHelp(s, String(s.value))}
          error={saving === s.key ? save.error : null}
          control={<Select label={s.label} options={s.choices} value={String(s.value)} busy={save.busy} onChoose={(v) => choose(s, v)} />}
        />
      ))}
      <div className="grid grid-cols-1 items-center gap-x-6 gap-y-2.5 px-5 py-4 max-md:px-4 max-md:py-3.5 md:grid-cols-[minmax(0,1fr)_auto]">
        <div className="min-w-0">
          <p className="text-[12.5px] text-fg-3">The agents the team has keep theirs until you apply these.</p>
          {applied && (
            <p role="status" className="mt-1 text-[12px] text-fg-2 [overflow-wrap:anywhere]">
              {applied.length ? `Applied to ${applied.map((a) => a.name).join(", ")}.` : "The team already has them."}
            </p>
          )}
          {apply.error && <p role="alert" className="mt-1 text-[12.5px] text-bad [overflow-wrap:anywhere]">{apply.error}</p>}
        </div>
        <button
          type="button"
          className={cx("btn justify-self-end text-[12.5px] max-md:justify-self-start", apply.busy && "animate-breathe")}
          disabled={!set || apply.busy || save.busy}
          title={set ? "Gives the agents whose main project this is the defaults that are set" : "Pick a model, effort or subagent model first"}
          onClick={() =>
            apply.run(async () => {
              const { applied, ...v } = await api.applyTeamDefaults(project);
              onSaved(v);
              setApplied(applied);
            })
          }
        >
          {apply.busy ? "Applying…" : "Apply to the team now"}
        </button>
      </div>
    </Rows>
  );
}

/** Read only: the repo's GitHub Actions minutes this month, and how far its Billing account is into its Included usage. */
function ActionsMinutes({ project }: { project: string }) {
  const [a, setA] = useState<ProjectActions | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    setA(null);
    setErr(null);
    api.projectActions(project).then(setA).catch((e) => setErr(errorText(e)));
  }, [project]);
  const settingsLink = (
    <Link to="/settings/accounts#github" className="text-accent hover:underline">
      Settings → Accounts
    </Link>
  );
  let body: React.ReactNode = null;
  if (a && a.repo === null) body = <p className="text-[12.5px] text-fg-3">{a.why}</p>;
  else if (a && a.repo !== null) {
    const o = a.account;
    const pct = usagePercent(o.minutes, o.included.minutes);
    const share = usagePercent(a.minutes, o.included.minutes);
    const plan =
      o.included.source === "presumed"
        ? "the Free plan, presumed"
        : o.included.plan === "other"
          ? "a plan of other minutes"
          : `the ${planLabel(o.included.plan)} plan${o.included.source === "github" ? " on GitHub" : ""}`;
    body = (
      <div className="space-y-2.5">
        {!a.read ? (
          <p className="text-[12.5px] text-fg-3">Not read yet: Loft reads {a.repo} every 15 minutes.</p>
        ) : a.private === false ? (
          <p className="text-[12.5px] text-fg-3">{a.repo} is public: GitHub doesn't bill its Actions minutes.</p>
        ) : (
          <div className="flex flex-wrap items-baseline justify-between gap-x-3 text-[13px]">
            <span className="text-fg [overflow-wrap:anywhere]">{a.repo}</span>
            <span className="font-mono text-[12.5px] tabular-nums">
              {a.minutes.toLocaleString()} min<span className="text-fg-3"> · {percentText(share)}% of the Included usage</span>
            </span>
          </div>
        )}
        <div className="space-y-1">
          <Meter pct={pct} tone={usageTone(pct)} />
          <p className="text-[11.5px] text-fg-3">
            {o.account}: {usageLine(o.minutes, o.dollars, o.included)}, {percentText(pct)}% of its Included usage{o.source === "billing" ? " as GitHub bills the org" : ""}, from {plan}{o.estimate ? " (an estimate)" : ""}. {o.included.source === "github" ? "Details" : "The plan is picked"} in {settingsLink}.
          </p>
        </div>
      </div>
    );
  }
  return (
    <SettingsCard title={`GitHub Actions${a && a.repo !== null ? ` · ${monthName(a.month)}` : ""}`} description="Minutes this month, each job rounded up as GitHub bills it. Read only." error={err}>
      {!a && !err && <div className="skeleton h-10 rounded-xl" />}
      {body}
    </SettingsCard>
  );
}
