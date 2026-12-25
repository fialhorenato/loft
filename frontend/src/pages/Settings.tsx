import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Link, Navigate, useLocation, useParams } from "react-router";
import { CircleUser, Download, Keyboard, Monitor, RotateCw, SlidersHorizontal, Smartphone, TriangleAlert, type LucideIcon } from "lucide-react";
import { api, type ActionsAccount, type ActionsAccounts, type AgentsSummary, type BackupStatus, type GithubBudget, type Settings, type SettingsView } from "../lib/api";
import { ESTIMATE_COMMAND, limitLine, monthName, parseMinutes, planLabel, percentText, resetLine, usageLine, usagePercent, usageTone, type PlanName } from "../lib/includedUsage";
import { exactDollars } from "../lib/usage";
import { useServerEvents, type ServerEvent } from "../lib/events";
import { PushSettings } from "./PushSettings";
import { MacAccess } from "./MacAccess";
import { FolderField } from "./FolderField";
import { HttpsAccess } from "./HttpsAccess";
import { VoiceOnThisMac } from "./VoiceOnThisMac";
import { SettingsCard } from "../components/SettingsCard";
import { SettingsField as Field } from "../components/SettingsField";
import { SETTINGS_PAGES, settingsHref, settingsPageOf, type SettingsPageId } from "../lib/settingsPages";
import { SettingsNav } from "../components/SettingsNav";
import { Callout, ErrorLine } from "../components/Callout";
import { ActionButton } from "../components/ActionButton";
import { errorText, useAction } from "../lib/useAction";
import { FloatingBar } from "../components/FloatingBar";
import { ConfirmDialog } from "../components/Dialog";
import { Toggle } from "../components/Toggle";
import { Meter } from "../components/Meter";
import { ElasticPill } from "../components/ElasticPill";
import { ClaudeLoginSection } from "./ClaudeLogin";
import { HerdrSetup } from "./HerdrSetup";
import { LeadDeliveryOption } from "./LeadDeliveryOption";
import { OlderBuildNotice, UpdateFrom } from "./UpdateFrom";
import { BUILD_OUTPUT_DAYS, IDLE_CLONE_DAYS, NOTES_WARN_MB, buildOutputDaysError, cx, idleCloneDaysError, notesWarnMbError } from "../lib/format";
import { DiskSettings } from "./DiskSettings";
import { fmtClock, fmtDateTime, relTime } from "../lib/time";
import { comboFromEvent, fixedShortcuts, formatCombo, isReserved, loadCombos, normalizeCombo, REBINDABLE, recording, saveCombo, SHORTCUTS_CHANGED, type Rebindable } from "../lib/shortcuts";
import { Keys } from "../components/Shortcuts";
import { usePoll } from "../hooks/usePoll";
import { useInfo, useMachine, useOffered } from "../hooks/useOffered";
import { useOrg, type RiskLimit } from "../lib/org";
import { RiskSlider } from "../components/RiskSlider";
import { PageHeader } from "../components/PageHeader";

const LABELS: Record<string, string> = { projects_dir: "Projects folder" };

/** Window event fired after a save, with the saved Settings as detail, so the navbar can follow. */
export const SETTINGS_SAVED = "loft:settings-saved";

/**
 * Hosted, in an org: how much a teammate's copy of a shared agent may run on this loft without asking. Each hand-off
 * is rated low, medium or high risk by a short Sonnet call on your own Claude login; riskier ones wait in Needs you.
 */
function Handoffs({ value, onChange }: { value: RiskLimit; onChange: (v: RiskLimit) => void }) {
  const org = useOrg();
  if (!org.on) return null;
  return (
    <SettingsCard id="handoffs" title="Hand-offs from teammates" description="How far a teammate's shared agent may go here without asking you.">
      <RiskSlider value={value} onChange={onChange} />
    </SettingsCard>
  );
}

const SOURCE_LABELS: Record<string, string> = {
  prs: "Pull request cards",
  mirror: "Issue mirror",
  repos: "Projects page",
  inbox: "GitHub inbox",
  user: "Your clicks",
  agent: "Agents' Loft tools",
  actions: "Actions minutes",
  other: "Other",
};

/** GitHub: Loft's token (`children`), what's left of GitHub's hourly limit (shared with the agents' own `gh`), where
 *  Loft's requests went, and each Billing account's Actions minutes this month against its Included usage. */
function GithubUsage({ children }: { children: ReactNode }) {
  const [b, setB] = useState<GithubBudget | null>(null);
  usePoll(() => api.githubBudget().then(setB).catch(() => {}), 15_000);
  const at = (s: number) => fmtClock(s);
  const rows = Object.entries(b?.by_source ?? {}).sort((x, y) => y[1].requests - x[1].requests);
  return (
    <SettingsCard id="github" title="GitHub">
      {children}
      {!b || Object.keys(b.resources).length === 0 ? (
        <p className="text-[12.5px] text-fg-3">No answer from GitHub yet since Loft started.</p>
      ) : (
        <div className="space-y-3">
          {Object.entries(b.resources).map(([name, r]) => (
            <div key={name} className="space-y-1">
              <div className="flex items-baseline justify-between text-[13px]">
                <span className="text-fg">{name === "core" ? "REST" : name === "graphql" ? "GraphQL" : name}: {r.remaining.toLocaleString()} of {r.limit.toLocaleString()} left</span>
                <span className="font-mono text-[11px] text-fg-3">resets {at(r.reset)}</span>
              </div>
              <Meter pct={(r.remaining / r.limit) * 100} tone={usageTone(100 - (r.remaining / r.limit) * 100)} />
            </div>
          ))}
          <p className="text-[11.5px] text-fg-3">The limit is per GitHub account, so the agents' own <code className="font-mono">gh</code> commands use it too.</p>
          <WorkflowScope scopes={b.scopes} />
          {rows.length > 0 && (
            <table className="w-full text-[12.5px]">
              <thead>
                <tr className="text-left font-mono text-[10.5px] uppercase tracking-wider text-fg-3">
                  <th className="py-1 font-normal">Loft's requests this hour</th>
                  <th className="py-1 text-right font-normal">counted</th>
                  <th className="py-1 text-right font-normal">free (304)</th>
                </tr>
              </thead>
              <tbody>
                {rows.map(([s, c]) => (
                  <tr key={s} className="border-t border-line">
                    <td className="py-1.5 text-fg-2">{SOURCE_LABELS[s] ?? s}</td>
                    <td className="py-1.5 text-right font-mono">{c.requests}</td>
                    <td className="py-1.5 text-right font-mono text-fg-3">{c.not_modified}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}
      <IncludedUsages />
    </SettingsCard>
  );
}

/** Whether Loft's own GitHub token can push changes to `.github/workflows/` (the `workflow` scope), which run with a
 *  repo's secrets once pushed to one of its branches. Git pushing over SSH or another credential isn't limited by it. */
function WorkflowScope({ scopes }: { scopes?: string[] | null }) {
  if (scopes === undefined) return null;
  const code = (s: string) => <code className="font-mono">{s}</code>;
  return (
    <p className="text-[12.5px] text-fg-2">
      {scopes === null ? (
        <>Workflows: GitHub lists no scopes for Loft's token (fine-grained or app), so check its Workflows permission on GitHub.</>
      ) : scopes.includes("workflow") ? (
        <>Workflows: Loft's token has the {code("workflow")} scope, so it can push changes to {code(".github/workflows/")}.</>
      ) : (
        <>Workflows: Loft's token has no {code("workflow")} scope, so it can't push changes to {code(".github/workflows/")} itself.</>
      )}{" "}
      Git pushes over SSH or with another credential aren't limited by it. Loft flags a PR that changes workflows or actions.
    </p>
  );
}

/** Each Billing account's GitHub Actions minutes this month against its Included usage, with its plan to pick: Needs
 *  you warns at 70%, 90% and 100% of it, picked or presumed. */
function IncludedUsages() {
  const [v, setV] = useState<ActionsAccounts | null>(null);
  const [err, setErr] = useState<string | null>(null);
  usePoll(
    () =>
      api
        .actionsAccounts()
        .then((v) => (setV(v), setErr(null)))
        .catch((e) => setErr(errorText(e))),
    60_000,
  );
  return (
    <div className="space-y-3 border-t border-line pt-4">
      <div className="eyebrow">Actions minutes{v ? ` · ${monthName(v.month)}` : ""}</div>
      {err && !v && <ErrorLine error={err} />}
      {!v && !err && <div className="skeleton h-12 rounded-xl" />}
      {v && v.accounts.length === 0 && <p className="text-[12.5px] text-fg-3">No repo on GitHub read yet: Loft reads each project's repo every 15 minutes.</p>}
      {v?.accounts.map((a) => <AccountUsage key={a.account} a={a} plans={v.plans ?? []} onSaved={setV} />)}
      <p className="text-[11.5px] text-fg-3">
        Per Billing account (the org or account that owns the repos), in minutes of GitHub's Linux runner{v?.linux_dollars_per_minute ? ` ($${v.linux_dollars_per_minute} each)` : ""}: the sum of its private repos Loft knows, each job rounded up to the minute (public repos are free) and weighted as GitHub uses up Included usage, by each runner's price over Linux's ({v?.weights ? `${v.weights}; ` : ""}self-hosted and skipped jobs none), or the org's own billed minutes when the token has <code className="font-mono">admin:org</code>.
        The Included usage comes from the plan GitHub says when the token may read it (<code className="font-mono">admin:org</code> on an org you own, <code className="font-mono">read:user</code> for your own account), else the plan you pick, Free until you do, and resets at 00:00 UTC on the 1st. At 70%, 90% and 100% of it, Needs you tells you, once a month each, with a link to the Billing account's billing on GitHub. When the token may read an org's budgets (an org admin or billing manager), its Actions budget says what happens once it's used up: the CI stops, or GitHub charges up to the budget.
      </p>
    </div>
  );
}

function AccountUsage({ a, plans, onSaved }: { a: ActionsAccount; plans: NonNullable<ActionsAccounts["plans"]>; onSaved: (v: ActionsAccounts) => void }) {
  const inc = a.included;
  const saved: PlanName | "" = inc.source === "chosen" ? inc.plan : "";
  const savedMinutes = inc.plan === "other" && inc.source === "chosen" ? String(inc.minutes) : "";
  // `other` picked but its minutes not saved yet.
  const [otherDraft, setOtherDraft] = useState<string | null>(null);
  useEffect(() => setOtherDraft(null), [saved, savedMinutes]);
  const save = useAction();
  const showOther = otherDraft !== null || saved === "other";
  const pick = (plan: string) => {
    // Left empty: clicking away without typing keeps the plan as it was.
    if (plan === "other") return setOtherDraft(savedMinutes);
    setOtherDraft(null);
    save.run(async () => onSaved(await api.setActionsPlan(a.account, plan === "" ? null : { plan: plan as Exclude<PlanName, "other"> })));
  };
  const draft = otherDraft ?? savedMinutes;
  const commit = () => {
    const minutes = parseMinutes(draft);
    if (minutes === undefined || (saved === "other" && String(minutes) === savedMinutes)) return setOtherDraft(null);
    save.run(async () => onSaved(await api.setActionsPlan(a.account, { plan: "other", minutes })));
  };
  const pct = usagePercent(a.minutes, inc.minutes);
  const priv = a.repos.filter((r) => r.private).sort((x, y) => y.minutes - x.minutes);
  const where =
    a.source === "billing"
      ? "As GitHub bills the org"
      : priv.length === 0
        ? "No private repo Loft knows"
        : `${priv.length} private repo${priv.length === 1 ? "" : "s"}: ${priv
            .slice(0, 3)
            .map((r) => `${r.repo.split("/")[1]} ${r.minutes.toLocaleString()} min`)
            .join(", ")}${priv.length > 3 ? ", …" : ""}`;
  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1 text-[13px]">
        <span className="min-w-0 [overflow-wrap:anywhere]">
          <span className="text-fg">{a.account}</span>
          {a.kind && <span className="ml-1.5 text-[11.5px] text-fg-3">{a.kind === "Organization" ? "org" : "account"}</span>}
        </span>
        <span className="font-mono text-[12.5px] tabular-nums">
          {usageLine(a.minutes, a.dollars, inc)}
          <span className="text-fg-3"> · {percentText(pct)}%</span>
        </span>
      </div>
      <Meter pct={pct} tone={usageTone(pct)} />
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5 text-[11.5px] text-fg-3">
        {inc.source === "github" ? (
          <span className="chip text-[11px]">plan on GitHub: {planLabel(inc.plan)}</span>
        ) : (
          <select
            className="input w-auto py-1 text-[12px]"
            aria-label={`GitHub plan of ${a.account}`}
            value={otherDraft !== null ? "other" : saved}
            disabled={save.busy}
            onChange={(e) => pick(e.target.value)}
          >
            <option value="">Plan not picked</option>
            {plans.map((p) => (
              <option key={p.plan} value={p.plan}>
                {planLabel(p.plan)} ({p.minutes.toLocaleString()} min / ${p.dollars})
              </option>
            ))}
            <option value="other">Other minutes</option>
          </select>
        )}
        {showOther && inc.source !== "github" && (
          <input
            className="input w-24 py-1 text-right font-mono text-[12px] tabular-nums"
            inputMode="numeric"
            placeholder="minutes"
            aria-label={`Included usage of ${a.account}, in minutes`}
            value={draft}
            disabled={save.busy}
            autoFocus={otherDraft !== null}
            onChange={(e) => setOtherDraft(e.target.value)}
            onBlur={commit}
            onKeyDown={(e) => e.key === "Enter" && commit()}
          />
        )}
        {inc.source === "presumed" && <span className="chip text-[11px]">presumed plan: Free</span>}
        <span>{resetLine(a.resets_at)}</span>
        {limitLine(a.budget) && <span title="The org's Actions budget on GitHub">{limitLine(a.budget)}</span>}
      </div>
      <p className="text-[11.5px] text-fg-3 [overflow-wrap:anywhere]">{where}</p>
      {a.estimate && (
        <p className="text-[11.5px] text-fg-3 [overflow-wrap:anywhere]">
          Estimate. To see the real number and plan: <code className="font-mono text-fg-2">{ESTIMATE_COMMAND}</code>
        </p>
      )}
      {save.error && <ErrorLine error={save.error} />}
    </div>
  );
}

const chip = (on: boolean) => cx("chip text-[12px]", on && "border-accent/40 text-accent");

/** Backups of Loft's database: the folder (saved with the other settings), the last backup, its error, and Back up now. */
function Backups({ folder, onFolder, folderErr }: { folder: string; onFolder: (v: string) => void; folderErr: string | null }) {
  const mac = useMachine();
  const [s, setS] = useState<BackupStatus | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const backUp = useAction();
  useEffect(() => {
    api.backups().then(setS).catch((e) => setErr(errorText(e)));
  }, []);
  const now = () => {
    setErr(null);
    backUp.run(async () => {
      try {
        setS(await api.backUpNow());
      } catch (e) {
        // The failure is recorded: show the last good backup next to it.
        api.backups().then(setS).catch(() => {});
        throw e;
      }
    });
  };
  const last = s?.last;
  return (
    <SettingsCard
      id="backups"
      title="Backups"
      action={
        <ActionButton type="button" variant="secondary" className="shrink-0" pending={backUp.busy} pendingLabel="Backing up…" onClick={now}>
          Back up now
        </ActionButton>
      }
      error={backUp.error ?? err ?? (s?.error ? `The last backup failed ${relTime(s.error.at)}: ${s.error.message}` : null)}
      loading={!s && !err && !backUp.error}
    >
        <div className="flex flex-wrap items-center gap-3">
          <p className="min-w-0 flex-1 text-[13px] text-fg">
            {!s ? " " : last ? (
              <span title={last.path}>
                Last backup {relTime(last.at)} · {fmtDateTime(last.at)} · {(last.bytes / 1e6).toFixed(1)} MB
              </span>
            ) : "No backup yet."}
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <button type="button" className={chip(folder === "")} aria-pressed={folder === ""} onClick={() => onFolder("")}>This {mac}</button>
          {s?.icloud && <button type="button" className={chip(folder === s.icloud)} aria-pressed={folder === s.icloud} onClick={() => onFolder(s.icloud!)}>iCloud Drive</button>}
        </div>
        {s?.icloud && folder === s.icloud && (
          <Callout tone="warn" icon={<TriangleAlert />}>
            Backups in iCloud Drive leave this {mac}: all your chats and your GitHub token are then stored by Apple. Save to use it.
          </Callout>
        )}
        <Field label="Backups folder" hint="Loft backs up its database and settings once a day." help={`Backups are owner-only; Loft keeps 7 daily and 4 weekly ones. Point the folder at an external disk to survive this ${mac}'s disk. A cloud folder like iCloud Drive sends your chats and GitHub token off this ${mac}. To restore, see docs/backups.md.`}>
          {(id) => <input id={id} className="input font-mono" placeholder={s?.dir ?? ""} value={folder} onChange={(e) => onFolder(e.target.value)} />}
        </Field>
        {folderErr && <p className="text-[12.5px] text-bad [overflow-wrap:anywhere]">{folderErr}</p>}
    </SettingsCard>
  );
}

/** The All-time spend: every run Loft has counted, which the home line no longer shows. */
function Spend() {
  const [all, setAll] = useState<AgentsSummary["all_time"] | null>(null);
  useEffect(() => {
    api.agentsSummary().then((r) => setAll(r.all_time)).catch(() => {});
  }, []);
  return (
    <SettingsCard id="spend" title="Spend" description="Estimated at API list prices.">
      <p className="text-[13px] text-fg" title="Every run since Loft started counting, deleted agents and cleared chats included">
        {all ? `All time: ${all.runs.toLocaleString("en-US")} runs · est. ${exactDollars(all.cost_usd)}` : " "}
      </p>
    </SettingsCard>
  );
}

/** The keyboard shortcuts: ⌘K and ⌘J can be recorded anew or reset, kept in this browser and used at once (no Save needed); the rest are fixed. */
function ShortcutSettings() {
  const offers = useOffered();
  const [combos, setCombos] = useState(loadCombos);
  const [listening, setListening] = useState<Rebindable | null>(null);
  const [hint, setHint] = useState<string | null>(null);

  const use = (id: Rebindable, c: string) => {
    saveCombo(id, c);
    setCombos(loadCombos());
    setHint(null);
    window.dispatchEvent(new Event(SHORTCUTS_CHANGED));
  };

  useEffect(() => {
    if (!listening) return;
    recording.on = true;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape" && !e.ctrlKey && !e.altKey && !e.metaKey) return setListening(null);
      if (/^(Shift|Control|Alt|Meta|OS)$/.test(e.key)) return;
      const c = comboFromEvent(e);
      if (!c) return setHint("Hold ⌘, Ctrl or Alt with the key.");
      if (isReserved(c)) return setHint(`${formatCombo(c)} is the browser's (copy, paste, close tab…). Pick another.`);
      const other = REBINDABLE.find((r) => r.id !== listening)!;
      if (formatCombo(c) === formatCombo(loadCombos()[other.id])) return setHint(`${formatCombo(c)} already does “${other.label}”. Pick another.`);
      use(listening, normalizeCombo(c));
      setListening(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      recording.on = false;
      window.removeEventListener("keydown", onKey, true);
    };
  }, [listening]);

  return (
    <div className="space-y-3">
      {REBINDABLE.map((r) => (
        <div key={r.id} className="flex flex-wrap items-center gap-2">
          <span className="min-w-0 flex-1 basis-40 text-[13px] text-fg-2">{r.label}</span>
          <kbd className="chip min-w-12 justify-center font-mono text-[12px]">{listening === r.id ? "Press keys…" : formatCombo(combos[r.id])}</kbd>
          <button type="button" className="btn" aria-label={listening === r.id ? "Cancel" : `Record ${r.label}`} onClick={() => { setHint(null); setListening((l) => (l === r.id ? null : r.id)); }}>
            {listening === r.id ? "Cancel" : "Record"}
          </button>
          {combos[r.id] !== r.default && listening !== r.id && (
            <button type="button" className="btn-ghost" onClick={() => use(r.id, r.default)}>
              Reset to {formatCombo(r.default)}
            </button>
          )}
        </div>
      ))}
      <span className="block text-[11.5px] text-fg-3">
        {hint ?? "Work anywhere, even while typing. Kept in this browser."}
      </span>
      <ul className="space-y-2 border-t border-line pt-3">
        {fixedShortcuts(offers).map((f) => (
          <li key={f.keys} className="flex items-center justify-between gap-3 text-[13px]">
            <span className="min-w-0 text-fg-2">{f.label}</span>
            <Keys keys={f.keys} />
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Where the top bar shows session, week, RAM and temperature: as meters in the bar, or in its status menu (the default). */
function Readings({ inBar, onChange }: { inBar: boolean; onChange: (inBar: boolean) => void }) {
  return (
    <div className="flex items-center gap-3 py-3">
      <div className="min-w-0 flex-1">
        <div id="readings-label" className="text-[13.5px] text-fg">Session, week, RAM and temperature</div>
        <div className="text-[11.5px] text-fg-3">{inBar ? "Always in the bar. In a narrow window they move into the status menu." : "In the status menu, behind the live pill."}</div>
      </div>
      <div role="group" aria-labelledby="readings-label" className="relative flex shrink-0 rounded-full border border-line bg-ink-900 p-0.5">
        <ElasticPill className="inset-y-0.5 bg-white/10" />
        {([["Bar", true], ["Menu", false]] as const).map(([name, v]) => (
          <button key={name} type="button" data-tab aria-pressed={inBar === v} onClick={() => onChange(v)} className={cx("hit-44 rounded-full px-3 py-1 text-[12px]", inBar === v ? "text-fg" : "text-fg-3 hover:text-fg")}>
            {name}
          </button>
        ))}
      </div>
    </div>
  );
}

const ICONS: Record<SettingsPageId, LucideIcon> = { general: SlidersHorizontal, updates: Download, accounts: CircleUser, mac: Monitor, devices: Smartphone, shortcuts: Keyboard };

/** Under the list: where the settings Loft keeps per project and per agent live. */
function Elsewhere() {
  const row = (to: string, name: string, where: string) => (
    <Link to={to} className="block rounded-xl px-2.5 py-1.5 text-fg-2 transition-colors hover:bg-white/[0.03] hover:text-fg">
      <span className="block text-[13px]">{name}</span>
      <span className="block text-[11.5px] text-fg-3">{where}</span>
    </Link>
  );
  return (
    <div className="space-y-1">
      <span className="eyebrow block px-2.5 pb-1">Elsewhere</span>
      {row("/projects", "Project settings", "On each Project page")}
      {row("/agents", "Agent settings", "In each agent's side panel")}
    </div>
  );
}

/** `/settings`: General, or the page holding the card an old `/settings#<card>` link names, keeping its query and hash. */
export function OldSettings() {
  const { search, hash } = useLocation();
  return <Navigate to={{ pathname: settingsHref(settingsPageOf(hash.slice(1))), search, hash }} replace />;
}

/** `/settings/:page`: one of Settings' six pages. The draft and its Save bar span the pages, so a change on one is
 *  kept while another is open. A page it doesn't know opens General. */
export default function SettingsPage() {
  const offers = useOffered();
  const mac = useMachine();
  const olderBuild = useInfo()?.older_build;
  const { page: id } = useParams();
  const page = SETTINGS_PAGES.find((p) => p.id === id);
  const [view, setView] = useState<SettingsView | null>(null);
  const [draft, setDraft] = useState<Settings | null>(null);
  // Write-only: undefined keeps the saved token, "" clears it.
  const [token, setToken] = useState<string | undefined>(undefined);
  const save = useAction();
  const [err, setErr] = useState<string | null>(null);
  const [folderErr, setFolderErr] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [restarting, setRestarting] = useState(false);
  const restartAsk = useAction();
  // The route keeps its scroller across pages: another page opens at its top, unless a #card link scrolls to the card.
  const scroller = useRef<HTMLDivElement>(null);
  const { hash } = useLocation();
  useLayoutEffect(() => {
    if (!hash && scroller.current) scroller.current.scrollTop = 0;
  }, [page?.id]); // eslint-disable-line react-hooks/exhaustive-deps

  const load = useCallback(() => api.settings().then((v) => {
    setView(v);
    return v;
  }), []);
  useEffect(() => {
    load().then((v) => setDraft(v.settings)).catch((e) => setErr(errorText(e)));
  }, [load]);
  // Keep the running-agents count fresh; it gates the restart.
  useServerEvents(
    useCallback((e: ServerEvent) => {
      if (e.type === "agent_updated") load().catch(() => {});
    }, [load]),
  );

  if (!page) return <Navigate to={settingsHref()} replace />;
  const named = (s: string) => s.replace("Mac", mac);

  const body = () => {
    if (!view || !draft) return err ? <ErrorLine error={err} /> : <div className="skeleton h-96 rounded-2xl" />;
    const set = <K extends keyof Settings>(k: K, v: Settings[K]) => setDraft({ ...draft, [k]: v });
    switch (page.id) {
      case "general":
        return (
          <>
            <SettingsCard id="general" title="Loft">
              <Field label="Projects folder" hint="Where your repos live." help="Type a path or a folder's name to see suggestions." restart>
                {(id) => <FolderField id={id} value={draft.projects_dir} onChange={(v) => set("projects_dir", v)} />}
              </Field>
              <Field label="Claude command" hint="What agents run.">
                {(id) => <input id={id} className="input font-mono" value={draft.claude_bin} onChange={(e) => set("claude_bin", e.target.value)} />}
              </Field>
              <Field label="SSH host" hint={`Leave empty if you only use Loft on this ${mac}.`} help="How other machines reach this one, e.g. loft. /code from them then opens VS Code over Remote-SSH (VS Code only).">
                {(id) => <input id={id} className="input font-mono" placeholder="none" value={draft.ssh_host} onChange={(e) => set("ssh_host", e.target.value)} />}
              </Field>
            </SettingsCard>
            <SettingsCard id="agents" title="Agents">
              <div className="divide-y divide-line border-t border-line">
                <div className="py-3">
                  <Toggle
                    on={draft.messaging_rules}
                    onChange={(v) => set("messaging_rules", v)}
                    label="Messaging rules for agents"
                    help="Tells every agent to message other agents only with a finding, report, verdict or request, never thanks or waiting notes."
                    end
                  />
                </div>
                <LeadDeliveryOption />
              </div>
            </SettingsCard>
            <Handoffs value={draft.handoff_auto_approve ?? "low"} onChange={(v) => set("handoff_auto_approve", v)} />
            <SettingsCard id="top-bar" title="Top bar">
              <div className="divide-y divide-line border-t border-line">
                <Readings inBar={!!draft.readings_in_bar} onChange={(v) => set("readings_in_bar", v)} />
                {offers.simulator && (
                  <div className="py-3">
                    <Toggle
                      on={draft.show_simulator}
                      onChange={(v) => set("show_simulator", v)}
                      label="Show Simulator"
                      help="Adds a tab to view and control a booted iOS Simulator on this Mac."
                      end
                    />
                  </div>
                )}
              </div>
            </SettingsCard>
          </>
        );
      case "updates":
        return (
          <>
            <SettingsCard id="updates" title="Updates">
              <div className="space-y-3 border-t border-line pt-3">
                {olderBuild && <OlderBuildNotice build={olderBuild} />}
                <Toggle
                  on={draft.auto_update}
                  // Off hides Update from, so a branch typed there goes back to the saved one: none is saved unseen.
                  onChange={(v) => setDraft({ ...draft, auto_update: v, update_from: v ? draft.update_from : view.settings.update_from })}
                  label="Install updates automatically"
                  help="Checks for new commits every minute. Installs once no agent is running, then restarts."
                  end
                />
                {draft.auto_update && <UpdateFrom value={draft.update_from ?? ""} saved={view.settings.update_from ?? ""} onChange={(v) => set("update_from", v)} />}
              </div>
            </SettingsCard>
            <Backups folder={draft.backup_dir ?? ""} onFolder={(v) => set("backup_dir", v)} folderErr={folderErr} />
          </>
        );
      case "accounts":
        return (
          <>
            <ClaudeLoginSection />
            <GithubUsage>
              <Field label="GitHub token" hint={view.github_token_set ? "A token is saved. Type a new one to replace it." : "Needed for private repos and merging PRs."} help={view.github_token_set ? undefined : "Without one, Loft uses gh auth token."}>
                {(id) => (
                  <div className="flex gap-2">
                    <input
                      id={id}
                      className="input font-mono"
                      type="password"
                      autoComplete="off"
                      placeholder={view.github_token_set && token === undefined ? "•••••••• saved" : "ghp_…"}
                      value={token ?? ""}
                      onChange={(e) => setToken(e.target.value)}
                    />
                    {view.github_token_set && (
                      <button type="button" className="btn shrink-0" onClick={() => setToken("")}>
                        Remove
                      </button>
                    )}
                  </div>
                )}
              </Field>
            </GithubUsage>
            <Spend />
          </>
        );
      case "mac":
        return (
          <>
            <DiskSettings
              idleHours={draft.idle_timeout_hours ?? 4}
              onIdleHours={(v) => set("idle_timeout_hours", v)}
              buildDays={draft.build_output_days ?? BUILD_OUTPUT_DAYS.default}
              savedBuildDays={view.settings.build_output_days ?? BUILD_OUTPUT_DAYS.default}
              onBuildDays={(v) => set("build_output_days", v)}
              cloneDays={draft.idle_clone_days ?? IDLE_CLONE_DAYS.default}
              savedCloneDays={view.settings.idle_clone_days ?? IDLE_CLONE_DAYS.default}
              onCloneDays={(v) => set("idle_clone_days", v)}
              notesMb={draft.notes_warn_mb ?? NOTES_WARN_MB.default}
              onNotesMb={(v) => set("notes_warn_mb", v)}
            />
            {offers.voice && <VoiceOnThisMac />}
            {offers.mac_access && <MacAccess />}
          </>
        );
      case "devices":
        return (
          <>
            <HttpsAccess />
            <PushSettings />
            {offers.herdr && <HerdrSetup />}
          </>
        );
      case "shortcuts":
        return (
          <SettingsCard id="shortcuts" title="Keyboard shortcuts">
            <ShortcutSettings />
          </SettingsCard>
        );
    }
  };

  const dirty = !!view && !!draft && (JSON.stringify(draft) !== JSON.stringify(view.settings) || token !== undefined);
  const restartFields = (view?.restart_fields ?? []) as string[];
  const dirtyRestart = !view || !draft ? [] : restartFields.filter((f) => JSON.stringify(draft[f as keyof Settings]) !== JSON.stringify(view.settings[f as keyof Settings]));

  const saveAll = () => {
    if (!draft) return;
    setErr(null);
    setFolderErr(null);
    const daysErr = buildOutputDaysError(draft.build_output_days ?? BUILD_OUTPUT_DAYS.default) ?? idleCloneDaysError(draft.idle_clone_days ?? IDLE_CLONE_DAYS.default) ?? notesWarnMbError(draft.notes_warn_mb ?? NOTES_WARN_MB.default);
    if (daysErr) return setErr(daysErr);
    save.run(async () => {
      // The backups folder goes on its own, after the rest: a folder the server refuses fails only that field.
      let v = await api.saveSettings({ ...draft, github_token: token, backup_dir: undefined });
      if (draft.backup_dir !== v.settings.backup_dir) {
        try {
          // No github_token: the view's is blank, and blank would clear it.
          v = await api.saveSettings({ ...v.settings, github_token: undefined, backup_dir: draft.backup_dir });
        } catch (e) {
          setFolderErr(errorText(e));
        }
      }
      setView(v);
      setDraft({ ...v.settings, backup_dir: draft.backup_dir });
      setToken(undefined);
      window.dispatchEvent(new CustomEvent(SETTINGS_SAVED, { detail: v.settings }));
    });
  };

  const restart = async () => {
    setErr(null);
    const sent = await restartAsk.run(async () => (await api.restart(), true));
    setConfirming(false);
    if (!sent) return;
    setRestarting(true);
    // Wait for the new process to answer.
    for (let i = 0; i < 60; i++) {
      await new Promise((r) => setTimeout(r, 1000));
      try {
        const v = await load();
        if (!v.pending_restart.length) break;
      } catch {
        /* still restarting */
      }
    }
    setRestarting(false);
  };

  const running = view?.running_agents ?? 0;
  const pending = view?.pending_restart ?? [];

  return (
    <div ref={scroller} className="h-full overflow-y-auto">
      <div className="mx-auto max-w-5xl px-5 pb-28 max-md:px-4">
        <PageHeader title="Settings" subtitle="How Loft runs on this Mac. Each project and each agent keeps its own settings." />
        <div className="grid grid-cols-1 items-start gap-8 max-md:gap-4 md:grid-cols-[210px_minmax(0,1fr)]">
          <SettingsNav label="Settings" items={SETTINGS_PAGES.map((p) => ({ to: settingsHref(p.id), label: named(p.label), icon: ICONS[p.id] }))} footer={<Elsewhere />} />
          <section className="min-w-0" aria-labelledby="settings-page">
            <h2 id="settings-page" className="text-[16px] font-medium tracking-[-0.01em]">{named(page.label)}</h2>
            <p className="mt-0.5 text-[13px] text-fg-2">{named(page.about)}</p>
            <div className="mt-3.5 space-y-5">
              {(pending.length > 0 || restarting) && (
                <Callout
                  tone="warn"
                  icon={<RotateCw className={cx(restarting && "animate-spin")} />}
                  action={!restarting && (
                    <button className="btn shrink-0" disabled={running > 0} onClick={() => setConfirming(true)}>
                      Restart now
                    </button>
                  )}
                >
                  {restarting ? (
                    "Restarting loft…"
                  ) : (
                    <>
                      <span className="text-fg">Restart to apply</span> {pending.map((f) => LABELS[f] ?? f).join(", ")}.
                      {running > 0 && <> Waiting for {running} running agent{running > 1 ? "s" : ""} to finish.</>}
                    </>
                  )}
                </Callout>
              )}
              {body()}
            </div>
          </section>
        </div>

        {(dirty || (view && err) || save.error || restartAsk.error) && (
          <FloatingBar at="bottom">
            {err || save.error || restartAsk.error ? (
              <ErrorLine error={save.error ?? restartAsk.error ?? err} />
            ) : (
              <span className="text-fg-2">
                Unsaved changes{dirtyRestart.length > 0 && <> · {dirtyRestart.map((f) => LABELS[f] ?? f).join(", ")} needs a restart</>}
              </span>
            )}
            {dirty && view && (
              <>
                <button className="btn-ghost" onClick={() => { setDraft(view.settings); setToken(undefined); setErr(null); save.setError(null); }}>
                  Discard
                </button>
                <ActionButton pending={save.busy} pendingLabel="Saving…" onClick={saveAll}>
                  Save
                </ActionButton>
              </>
            )}
          </FloatingBar>
        )}

        {confirming && (
          <ConfirmDialog
            title="Restart loft?"
            body={
              <>
                This applies {pending.map((f) => LABELS[f] ?? f).join(", ")}. It takes a few seconds; open tabs reconnect on their own.
                {running > 0 && <span className="mt-2 block text-warn">{running} agent{running > 1 ? "s are" : " is"} running. Restart once they finish.</span>}
              </>
            }
            confirmLabel="Restart"
            pendingLabel="Restarting…"
            pending={restartAsk.busy}
            disabled={running > 0}
            onConfirm={restart}
            onClose={() => setConfirming(false)}
          />
        )}
      </div>
    </div>
  );
}
