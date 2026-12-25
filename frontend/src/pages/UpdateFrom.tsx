import { useCallback, useEffect, useState } from "react";
import { TriangleAlert } from "lucide-react";
import { api, type OlderBuild, type UpdateStatus } from "../lib/api";
import { useLiveConnection, useServerEvents, type ServerEvent } from "../lib/events";
import { cx } from "../lib/format";
import { Callout } from "../components/Callout";
import { UpdateToButton } from "../components/UpdateStatus";
import { RunTimer } from "../components/RunTimer";
import { SettingsField } from "../components/SettingsField";
import { SWITCH_WARNING, UPDATE_BRANCHES, runningOn, staysOn, switches, updateStep, updateView } from "../lib/updateFrom";

/** Settings → Preferences, in auto-update's row: the branch of origin Loft follows, the Update status (the branch and
 * commit it runs, or why it can't update), and the warning before a switch. `value` is the draft, `saved` the
 * setting in effect; "" follows the checkout's own branch, shown as the placeholder. */
export function UpdateFrom(p: { value: string; saved: string; onChange: (v: string) => void }) {
  const [status, setStatus] = useState<UpdateStatus | null>(null);
  const live = useLiveConnection();
  useEffect(() => {
    api.update().then(setStatus).catch(() => {});
  }, []);
  useServerEvents(
    useCallback((e: ServerEvent) => {
      if (e.type === "update") setStatus(e.status);
    }, []),
  );
  return <UpdateFromView {...p} status={status} live={live} />;
}

export function UpdateFromView({ value, saved, status, live, onChange }: { value: string; saved: string; status: UpdateStatus | null; live: boolean; onChange: (v: string) => void }) {
  const following = saved || status?.branch || "";
  const view = status && updateView(status);
  const step = status && updateStep(status);
  const stays = staysOn(value, status);
  return (
    <div className="space-y-2">
      <SettingsField label="Update from" hint="The branch of origin Loft follows. Pick one or type its name." help="Switching fetches the branch, checks it out, rebuilds Loft and restarts once no agent runs. Refused while Loft's checkout has changes or commits that aren't on origin.">
        {(id) => (
          <>
            <input
              id={id}
              list={`${id}-branches`}
              className="input font-mono"
              autoComplete="off"
              spellCheck={false}
              placeholder={following}
              value={value}
              onChange={(e) => onChange(e.target.value)}
            />
            <datalist id={`${id}-branches`}>
              {UPDATE_BRANCHES.map((b) => <option key={b} value={b} />)}
            </datalist>
          </>
        )}
      </SettingsField>
      {view && (
        <div role="status" className="flex flex-wrap items-baseline gap-x-1.5 font-mono text-[11.5px] text-fg-3 [overflow-wrap:anywhere]">
          <span className={cx("size-1.5 shrink-0 self-center rounded-full", view.dot)} />
          {step ? (
            <span data-step className="text-fg-2">
              {/* In a live region: the ticking time is hidden from screen readers, which read the step when it changes.
                  The step only moves with the event stream: while it's down, no ticking time that may be stale (as in the bar). */}
              {step.text}
              {live && <span aria-hidden="true"> · <RunTimer startedAt={step.since} /></span>}
            </span>
          ) : (
            <span>{view.label}</span>
          )}
          <span className="max-sm:hidden" aria-hidden="true">·</span>
          <span className="text-fg-2 max-sm:basis-full">{runningOn(status)}</span>
          {(status.phase === "blocked" || status.phase === "error") && <span data-why className={cx("basis-full whitespace-pre-wrap", status.phase === "blocked" && "font-sans")}>{view.title}</span>}
        </div>
      )}
      {status?.phase === "available" && (
        // The subject, then the button, which goes under it when the row wraps.
        <div data-update-to className="flex flex-wrap items-center gap-x-3 gap-y-2 text-[12.5px]">
          {status.subject && <span className="min-w-0 text-fg-2 [overflow-wrap:anywhere]">{status.subject}</span>}
          <UpdateToButton s={status} />
        </div>
      )}
      {stays && <p data-stays className="text-[12px] text-fg-3">{stays}</p>}
      {switches(value, following) && (
        <Callout tone="warn" icon={<TriangleAlert />}>
          {SWITCH_WARNING}
        </Callout>
      )}
    </div>
  );
}

/** Settings → Updates & backups, above auto-update, whether it's on or off: start.sh's build failed and Loft runs the older
 *  build on disk, until a build that works starts. */
export function OlderBuildNotice({ build }: { build: OlderBuild }) {
  return (
    <Callout tone="warn" icon={<TriangleAlert />}>
      <p className="font-medium text-fg">Loft is running an older build: the last build failed</p>
      <p className="mt-0.5 text-fg-3">
        It runs <span className="font-mono">{build.running}</span>; the checkout is at <span className="font-mono">{build.head}</span>.
      </p>
      <pre data-error className="mt-1.5 max-h-48 overflow-auto whitespace-pre-wrap font-mono text-[11.5px] text-fg-2">{build.error}</pre>
      <p className="mt-1.5">{build.fix}</p>
    </Callout>
  );
}
