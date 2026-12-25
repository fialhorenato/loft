import { useEffect, useState, type ReactNode } from "react";
import { Link, useLocation } from "react-router";
import { ChevronRight, TriangleAlert } from "lucide-react";
import { api, type AgentDevice, type CleanLog, type WorkspaceSizes } from "../lib/api";
import { SettingsCard } from "../components/SettingsCard";
import { SettingsField as Field } from "../components/SettingsField";
import { HelpHint } from "../components/HelpHint";
import { CleanLogView } from "../components/CleanLog";
import { errorText } from "../lib/useAction";
import { BUILD_OUTPUT_DAYS, IDLE_CLONE_DAYS, NOTES_WARN_MB, buildOutputDaysError, cx, daysText, fmtBytes, idleCloneDaysError, notesWarnMbError } from "../lib/format";
import { cleanOwner, followLog, sizesAge } from "../lib/clean";
import { usePoll } from "../hooks/usePoll";
import { relTime } from "../lib/time";
import { useOffered } from "../hooks/useOffered";

export type DiskProps = {
  idleHours: number;
  onIdleHours: (v: number) => void;
  /** As typed, maybe not a whole number in range (NaN when empty); `savedBuildDays` is what the sweep goes by. */
  buildDays: number;
  savedBuildDays: number;
  onBuildDays: (v: number) => void;
  /** As for `buildDays`, the days until the sweep deletes an idle clone git says is safe. */
  cloneDays: number;
  savedCloneDays: number;
  onCloneDays: (v: number) => void;
  /** As for `buildDays`, the MB an agent's notes/ + scratch/ pass for a warning in Needs you. */
  notesMb: number;
  onNotesMb: (v: number) => void;
};

/** A whole number (of days, of MB) typed in a field, NaN when empty, its refusal under it. */
function DaysInput({ id, days, range, error, onDays }: { id: string; days: number; range: { min: number; max: number }; error: string | null; onDays: (v: number) => void }) {
  return (
    <div className="space-y-1">
      <input
        id={id}
        className="input w-24"
        type="number"
        min={range.min}
        max={range.max}
        step={1}
        value={Number.isNaN(days) ? "" : days}
        aria-invalid={!!error}
        onChange={(e) => onDays(e.target.value.trim() === "" ? NaN : Number(e.target.value))}
      />
      {error && <p className="text-[12.5px] text-bad">{error}</p>}
    </div>
  );
}

/** One row of the card: its label, and its value once its own request answered, a skeleton bar until then, or the
 * error of that request alone. */
function Row({ label, help, value, error, children }: { label: string; help?: string; value: ReactNode; error?: string | null; children?: ReactNode }) {
  return (
    <div className="py-2.5" data-disk-row={label}>
      <div className="flex items-center gap-3 text-[13px]">
        <span className="text-fg">{label}</span>
        {help && <HelpHint label={label}>{help}</HelpHint>}
        <span className="ml-auto min-w-0 text-right text-fg-2">
          {error ? (
            <span role="alert" className="inline-flex items-center gap-1.5 text-bad [overflow-wrap:anywhere]"><TriangleAlert className="size-3.5 shrink-0" />{error}</span>
          ) : value ?? <span aria-hidden className="skeleton inline-block h-3 w-24 rounded-md align-middle" />}
        </span>
      </div>
      {children}
    </div>
  );
}

/** Settings → Disk: the free space, the last clean and the agents' Simulator devices, each filled in when its own
 * request answers; Check space opens Clean. The sweep's numbers are folded under Automatic cleanup settings. */
export function DiskSettings({ idleHours, onIdleHours, buildDays, savedBuildDays, onBuildDays, cloneDays, savedCloneDays, onCloneDays, notesMb, onNotesMb }: DiskProps) {
  const offers = useOffered();
  const [s, setS] = useState<WorkspaceSizes | null>(null);
  const [sErr, setSErr] = useState<string | null>(null);
  const [last, setLast] = useState<CleanLog | null>(null);
  const [lastErr, setLastErr] = useState<string | null>(null);
  const [devices, setDevices] = useState<AgentDevice[] | null>(null);
  const [devErr, setDevErr] = useState<string | null>(null);
  // The log on screen: live while cleaning, then the summary.
  const [shown, setShown] = useState<CleanLog | null>(null);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    api.workspaces().then(setS).catch((e) => setSErr(errorText(e)));
    api.cleanLog().then(setLast).catch((e) => setLastErr(errorText(e)));
    api.agentDevices().then((d) => setDevices(d.devices)).catch((e) => setDevErr(errorText(e)));
  }, []);
  // `?log=sweep` or `?log=clean` (the update status's link while a restart waits for one): that run's log, live. On
  // each visit to the link, also when Settings is already open.
  const location = useLocation();
  useEffect(() => {
    const log = new URLSearchParams(location.search).get("log");
    if (log === "sweep" || log === "clean") api.cleanLog(log === "sweep").then((l) => { setFails(0); setShown(l); }).catch(() => {});
  }, [location.key]); // eslint-disable-line react-hooks/exhaustive-deps
  // Old sizes are measured again in the background: the new ones show once done.
  usePoll(s?.measuring ? () => api.workspaces().then(setS).catch(() => {}) : null, 3000);
  // A sweep or clean that was running when the page loaded: the row and its log follow it until it ends.
  usePoll(last?.running ? () => api.cleanLog().then(setLast).catch(() => {}) : null, 2000);
  // The log on screen follows its own run, a sweep or the user's clean, never the other one. Three failed polls in a
  // row: it says it lost touch instead of spinning on.
  const [fails, setFails] = useState(0);
  usePoll(shown?.running ? () => api.cleanLog(!!shown.sweep).then((l) => { setFails(0); setShown((cur) => followLog(cur, l)); }).catch(() => setFails((n) => n + 1)) : null, 2000);
  const name = (id: string) => cleanOwner(s?.agents, id);
  const low = s?.free_bytes != null && s.free_bytes < s.low_disk_bytes;
  const errors = [buildOutputDaysError(buildDays), idleCloneDaysError(cloneDays), notesWarnMbError(notesMb)];
  // A refused number opens the fold, so the error under it shows.
  const unfolded = open || errors.some(Boolean);
  const free = s && (s.free_bytes == null ? "Unknown" : <span className={cx(low && "text-warn")}>{fmtBytes(s.free_bytes)} free{low && " · disk almost full"}</span>);
  const cleaned = last && (last.at ? (
    <>
      {relTime(last.at)} · freed {fmtBytes(last.freed_bytes)}
      {last.failed > 0 && <span className="text-bad"> · {last.failed} failed</span>}
      <button type="button" className="ml-2 text-accent hover:underline" onClick={() => { setFails(0); setShown(last); }}>View log</button>
    </>
  ) : "Never");
  const simulators = devices && (devices.length === 0 ? "None" : `${devices.length} device${devices.length === 1 ? "" : "s"} · ${fmtBytes(devices.reduce((n, d) => n + d.bytes, 0))}`);
  return (
    <SettingsCard id="workspaces" title="Disk">
      <div className="divide-y divide-line border-t border-line">
        <Row label="Free space" value={free} error={sErr} />
        <Row label="Last clean" value={cleaned} error={lastErr} />
        {offers.simulator && (
          <Row label="Simulators" value={simulators} error={devErr}>
            {devices && devices.length > 0 && (
              <ul className="mt-2 space-y-1.5 text-[13px]">
                {devices.map((d) => (
                  <li key={d.udid} className="flex items-center gap-3">
                    <span className="min-w-0 flex-1 truncate text-fg-2" title={d.udid}>{d.agent ? d.agent.name : `Orphaned · ${d.name}`}</span>
                    <span className={cx("shrink-0 text-[12px]", d.state === "Booted" ? "text-good" : "text-fg-3")}>{d.state === "Booted" ? "Booted" : "Shut down"}</span>
                    <span className="w-16 shrink-0 text-right tabular-nums text-fg">{fmtBytes(d.bytes)}</span>
                  </li>
                ))}
              </ul>
            )}
          </Row>
        )}
        <Row
          label="Rust build cache"
          help="sccache, shared by agents. Off unless a project turns it on in its Project settings. Install it with brew install sccache."
          value={s && (s.sccache.installed ? `${fmtBytes(s.sccache.bytes)} of ${fmtBytes(s.sccache.limit_bytes)}` : "Not installed")}
          error={sErr}
        />
        <div className="flex items-center gap-3 py-2.5">
          {!sErr && <span role="status" className="text-[12.5px] text-fg-3">{s ? sizesAge(s) : "Measuring workspaces…"}</span>}
          <Link to="/settings/mac/clean" className="btn ml-auto shrink-0">Check space</Link>
        </div>
        <div className="space-y-4 pt-2.5">
          <div className="flex items-center gap-2">
            <button type="button" aria-expanded={unfolded} className="inline-flex items-center gap-1 text-[13px] text-fg-2 hover:text-fg" onClick={() => setOpen(!unfolded)}>
              <ChevronRight className={cx("size-3.5 transition-transform", unfolded && "rotate-90")} />
              Automatic cleanup settings
            </button>
            <HelpHint label="Automatic cleanup">
              Check space lists what's in every agent's workspace; Delete selected removes what you tick. A clone, a main clone too, can be ticked once git says everything in it is pushed (the agent clones it again); notes and uploads stay unless you tick them. Loft also removes build output untouched for {daysText(savedBuildDays)}, daily and in the workspaces of a ticket's agents when it ends, and the same in Xcode's DerivedData from agents' builds (your projects' entries stay), a clone untouched for {daysText(savedCloneDays)} once git says everything in it is pushed (its DerivedData goes with it), a ticket's scratch folder once the ticket is closed (one whose clones git doesn't clear once untouched for {daysText(savedCloneDays)}), and other scratch and test output in notes after 7 days. Notes and scratch past the warning are never deleted for it: Needs you tells you, and Clean marks the agent.
            </HelpHint>
          </div>
          {unfolded && (
            <>
              <Field label="Idle timeout (hours)" hint="Then Loft stops what the agent left running." help="That means processes like a dev server, and the agent's Simulator device is shut down. Devices left under an agent's old name, or of a deleted agent, are deleted. Your own devices are never touched.">
                {(id) => (
                  <input id={id} className="input w-24" type="number" min={1} value={idleHours} onChange={(e) => onIdleHours(Math.max(1, Math.round(Number(e.target.value)) || 1))} />
                )}
              </Field>
              <Field label="Delete build output untouched for (days)" hint="The daily sweep removes it, like target or node_modules." help={`Only folders a build tool makes again, beside the file that proves it, or outside clones holding the file their tool leaves (docs/sweep-rules.md). A working agent's folders and folders git tracks stay. ${BUILD_OUTPUT_DAYS.default} by default.`}>
                {(id) => <DaysInput id={id} days={buildDays} range={BUILD_OUTPUT_DAYS} error={errors[0]} onDays={onBuildDays} />}
              </Field>
              <Field label="Delete clones untouched for (days)" hint="Once git says everything in the clone is pushed." help={`The daily sweep deletes a clone or worktree in an agent's workspace. Git is checked again just before: anything uncommitted, unpushed, stashed or tagged only locally keeps the clone, and the log says why. A working agent's clones stay. The agent clones the project again on its next ticket. A closed ticket's scratch folder whose clones git doesn't clear goes after these days too, with no git check: scratch is throwaway. ${IDLE_CLONE_DAYS.default} by default.`}>
                {(id) => <DaysInput id={id} days={cloneDays} range={IDLE_CLONE_DAYS} error={errors[1]} onDays={onCloneDays} />}
              </Field>
              <Field label="Warn when an agent's notes/ + scratch/ pass (MB)" hint="Needs you says so, and Clean marks the agent." help={`Measured when the agent's run ends and after each sweep or clean. A warning you dismissed shows again the next time they pass. Nothing is deleted for the warning: you pick what goes in Clean. ${NOTES_WARN_MB.default} by default.`}>
                {(id) => <DaysInput id={id} days={notesMb} range={NOTES_WARN_MB} error={errors[2]} onDays={onNotesMb} />}
              </Field>
            </>
          )}
        </div>
      </div>
      {shown && <CleanLogView log={shown} name={name} lost={fails >= 3} onClose={() => setShown(null)} />}
    </SettingsCard>
  );
}
