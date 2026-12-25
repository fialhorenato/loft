import { useRef } from "react";
import { X } from "lucide-react";
import type { CleanLog, CleanSkip } from "../lib/api";
import { cleanLineText, cleanNow, oneLine, type CleanNow } from "../lib/clean";
import { fmtBytes } from "../lib/format";
import { relTime } from "../lib/time";
import { CopyButton } from "./CopyButton";
import { Dialog } from "./Dialog";
import { RunIndicator } from "./RunTimer";

/** Groups items by agent, in the order they come. */
function byAgent<T extends { agent: string }>(items: T[]): [string, T[]][] {
  const m = new Map<string, T[]>();
  for (const i of items) m.set(i.agent, [...(m.get(i.agent) ?? []), i]);
  return [...m];
}

/** Copies the equivalent `rm -rf` commands, by agent. */
export function CopyCommands({ items, name }: { items: { agent: string; command: string }[]; name: (id: string) => string }) {
  const text = byAgent(items)
    .map(([agent, xs]) => [`# ${oneLine(name(agent))}`, ...xs.map((x) => x.command)].join("\n"))
    .join("\n\n");
  return <CopyButton text={text + "\n"} label="Copy commands" className="btn-ghost text-[12.5px]" disabled={items.length === 0} />;
}

/** Says the commands shown are what Loft's removal amounts to, not what it runs. */
export const EQUIVALENT = "Commands are the equivalent of each removal; Loft removes the paths itself.";

function Skipped({ skipped, name }: { skipped: CleanSkip[]; name: (id: string) => string }) {
  if (skipped.length === 0) return null;
  return (
    <div className="space-y-1">
      <p className="eyebrow">Skipped</p>
      <ul className="space-y-0.5 text-[12.5px] text-fg-3">
        {skipped.map((k, i) => (
          <li key={i} className="flex gap-2">
            <span className="min-w-0 flex-1 truncate">
              {name(k.agent)}
              {k.rel && <span className="font-mono"> / {k.rel}</span>}
            </span>
            <span className="shrink-0">{k.reason}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * A clean's log: each removal (or its error) as it happens, with the running total, then the summary. Only a view:
 * closing it (Hide while it runs) leaves the clean going. Capped to the screen; only the list scrolls. While it runs,
 * the run line says how long and what it did last, so it never looks frozen; `lost`: Loft stopped answering, so it
 * says so instead.
 */
export function CleanLogView({ log, name, lost = false, onClose }: { log: CleanLog; name: (id: string) => string; lost?: boolean; onClose: () => void }) {
  const now = useRef<CleanNow | null>(null);
  now.current = log.running ? cleanNow(log, now.current) : null;
  const live = log.running && !lost;
  const took = log.at && log.ended_at ? Date.parse(log.ended_at) - Date.parse(log.at) : null;
  return (
    <Dialog title={live ? "Cleaning" : "Clean log"} size="xl" onClose={onClose} className="flex !max-h-[85dvh] flex-col gap-4 !overflow-hidden p-5">
      <div className="flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <h3 className="text-[15px] font-medium">{log.running ? (log.title || "Cleaning").replace(/…$/, "") : `${log.title || log.what || "Clean"} ${log.at ? relTime(log.at) : ""}`}</h3>
          <p className="mt-1 text-[13px] text-fg-2">
            Freed {fmtBytes(log.freed_bytes)} · {log.removed} removed · {log.skipped.length} skipped
            {log.failed > 0 && <span className="text-bad"> · {log.failed} failed</span>}
          </p>
          {live ? (
            <RunIndicator running startedAt={log.at} status={now.current?.text} />
          ) : log.running ? (
            <p className="flex items-center gap-2 py-2 pl-1 font-mono text-[12px] text-warn">
              <span className="text-[15px] leading-none" aria-hidden="true">✻</span>
              <span role="status">Lost touch with Loft</span>
            </p>
          ) : (
            took != null && <RunIndicator running={false} durationMs={took} endedAt={log.ended_at!} />
          )}
        </div>
        <button className="btn-ghost -mr-2 -mt-1" onClick={onClose} aria-label="Close"><X className="size-4" /></button>
      </div>
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto">
        {live && log.lines.length === 0 && (
          <div className="space-y-2" aria-hidden="true">
            {["w-3/4", "w-2/3", "w-1/2"].map((w) => <div key={w} className={`skeleton h-3.5 rounded ${w}`} />)}
          </div>
        )}
        {byAgent(log.lines).map(([agent, lines]) => (
          <div key={agent} className="space-y-0.5">
            <p className="text-[13px] font-medium">{name(agent)}</p>
            <ul className="space-y-0.5 font-mono text-[12px]">
              {lines.map((l) => (
                <li key={l.path} className="break-all">
                  <span className={l.error ? "text-bad" : "text-fg-2"}>{cleanLineText(l)}</span>
                  {l.command && <span className="block text-[11.5px] text-fg-3">{l.command}</span>}
                </li>
              ))}
            </ul>
          </div>
        ))}
        {!log.running && log.lines.length === 0 && <p className="text-[13px] text-fg-3">Nothing was removed.</p>}
        <Skipped skipped={log.skipped} name={name} />
      </div>
      {log.lines.some((l) => l.command) && <p className="text-[12px] text-fg-3">{EQUIVALENT}</p>}
      <div className="flex justify-end gap-2">
        <CopyCommands items={log.lines.filter((l) => l.command)} name={name} />
        <span className="flex-1" />
        <button className={live ? "btn" : "btn-primary"} onClick={onClose} title={live ? "The clean keeps going" : undefined}>
          {live ? "Hide" : "Done"}
        </button>
      </div>
    </Dialog>
  );
}
