import { Check, Hand, TriangleAlert } from "lucide-react";
import type { RiskLimit } from "../lib/org";
import { cx } from "../lib/format";

/** The stops, lowest first: how far a teammate's hand-off may go without asking. */
const STOPS: { value: RiskLimit; label: string; color: string }[] = [
  { value: "none", label: "Ask always", color: "var(--color-fg-3)" },
  { value: "low", label: "Low", color: "var(--color-good)" },
  { value: "medium", label: "Medium", color: "var(--color-warn)" },
  { value: "high", label: "High", color: "var(--color-bad)" },
];

/** What each risk level covers, as the rating call sees it (org.rs RISK_PROMPT). */
const LEVELS: { risk: string; examples: string[] }[] = [
  { risk: "Low", examples: ["Read logs and files", "Check a deploy's or service's status", "Run tests", "Answer a question"] },
  { risk: "Medium", examples: ["Deploy a preview or staging", "Push a branch, open a pull request", "Edit files, install dev packages"] },
  { risk: "High", examples: ["Deploy to production", "Delete data or resources", "Change keys or access", "Send messages, spend money"] },
];

const SUMMARY: Record<RiskLimit, { title: string; text: string }> = {
  none: {
    title: "Every hand-off waits for you",
    text: "Nothing runs on your login until you say so in Needs you. The safest choice, and the slowest for your teammates.",
  },
  low: {
    title: "Reads and checks run by themselves",
    text: "Requests that only look at things go straight through. Anything that changes something waits for you in Needs you.",
  },
  medium: {
    title: "Changes you can undo run by themselves",
    text: "Previews, branches and pull requests go straight through. Anything hard to undo, or that reaches people or money, waits for you.",
  },
  high: {
    title: "Everything runs without asking",
    text: "Your teammates' copies can deploy to production, delete things and use your keys with nobody checking first.",
  },
};

/**
 * How much a teammate's copy of a shared agent may run on this loft without asking: a four-stop slider, and beneath it
 * what the chosen stop lets through and what still waits.
 */
export function RiskSlider({ value, onChange }: { value: RiskLimit; onChange: (v: RiskLimit) => void }) {
  const at = Math.max(0, STOPS.findIndex((s) => s.value === value));
  const stop = STOPS[at];
  const pct = (at / (STOPS.length - 1)) * 100;
  const runs = LEVELS.slice(0, at);
  const waits = LEVELS.slice(at);
  const summary = SUMMARY[stop.value];
  return (
    <div className="space-y-5">
      <div className="px-2.5 pt-2">
        <div className="relative h-6">
          {/* The track, filled up to the chosen stop in its color. */}
          <div className="absolute inset-x-0 top-1/2 h-1.5 -translate-y-1/2 rounded-full bg-ink-700" />
          <div
            className="absolute left-0 top-1/2 h-1.5 -translate-y-1/2 rounded-full transition-all duration-300"
            style={{ width: `${pct}%`, background: `linear-gradient(90deg, var(--color-good), ${stop.color})`, opacity: at === 0 ? 0 : 1 }}
          />
          {STOPS.map((s, i) => (
            <span
              key={s.value}
              className={cx("absolute top-1/2 size-2.5 -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-ink-900 transition-colors", i <= at && i > 0 ? "" : "bg-ink-600")}
              style={{ left: `${(i / (STOPS.length - 1)) * 100}%`, background: i <= at && i > 0 ? s.color : undefined }}
            />
          ))}
          <span
            className="pointer-events-none absolute top-1/2 size-5 -translate-x-1/2 -translate-y-1/2 rounded-full border-[3px] bg-ink-950 shadow-[0_2px_10px_rgba(0,0,0,0.5)] transition-all duration-300"
            style={{ left: `${pct}%`, borderColor: stop.color, boxShadow: `0 0 0 5px color-mix(in srgb, ${stop.color} 18%, transparent)` }}
          />
          {/* The real control: keyboard and screen readers work as for any slider. */}
          <input
            type="range"
            min={0}
            max={STOPS.length - 1}
            step={1}
            value={at}
            onChange={(e) => onChange(STOPS[Number(e.target.value)].value)}
            aria-label="Run teammates' hand-offs without asking up to"
            aria-valuetext={stop.label}
            className="absolute -inset-x-2.5 inset-y-0 w-[calc(100%+1.25rem)] cursor-pointer opacity-0"
          />
        </div>
        <div className="relative mt-2 h-4">
          {STOPS.map((s, i) => (
            <button
              key={s.value}
              type="button"
              onClick={() => onChange(s.value)}
              className={cx(
                "absolute -translate-x-1/2 whitespace-nowrap font-mono text-[10.5px] uppercase tracking-wider transition-colors",
                i === 0 && "translate-x-[-0.625rem]",
                i === STOPS.length - 1 && "translate-x-[calc(-100%+0.625rem)]",
                i === at ? "text-fg" : "text-fg-3 hover:text-fg-2",
              )}
              style={{ left: `${(i / (STOPS.length - 1)) * 100}%`, color: i === at ? stop.color : undefined }}
            >
              {s.label}
            </button>
          ))}
        </div>
      </div>

      <div className="overflow-hidden rounded-xl border border-line bg-ink-850/60">
        <div key={stop.value} className="animate-rise space-y-1 border-b border-line px-4 py-3.5">
          <div className="flex items-center gap-2 text-[14px] font-medium text-fg">
            <span className="size-2 rounded-full" style={{ background: stop.color }} />
            {summary.title}
          </div>
          <p className="text-[12.5px] leading-relaxed text-fg-2">{summary.text}</p>
        </div>
        <div className="grid sm:grid-cols-2">
          <Column title="Runs by itself" icon={<Check className="size-3.5" />} tone="text-good" levels={runs} empty="Nothing: you decide each one." />
          <Column title="Waits for you" icon={<Hand className="size-3.5" />} tone="text-fg-2" levels={waits} empty="Nothing: every hand-off runs at once." border />
        </div>
        {stop.value === "high" && (
          <div className="flex items-start gap-2 border-t border-bad/20 bg-bad/[0.06] px-4 py-2.5 text-[12px] leading-snug text-bad">
            <TriangleAlert className="mt-px size-3.5 shrink-0" />
            Only choose this if you'd hand every teammate your keys yourself.
          </div>
        )}
      </div>
    </div>
  );
}

function Column({ title, icon, tone, levels, empty, border }: { title: string; icon: React.ReactNode; tone: string; levels: typeof LEVELS; empty: string; border?: boolean }) {
  return (
    <div className={cx("space-y-2.5 px-4 py-3.5", border && "border-line max-sm:border-t sm:border-l")}>
      <div className={cx("flex items-center gap-1.5 font-mono text-[10.5px] uppercase tracking-wider", tone)}>
        {icon}
        {title}
      </div>
      {levels.length === 0 ? (
        <p className="text-[12.5px] text-fg-3">{empty}</p>
      ) : (
        <div className="space-y-2.5">
          {levels.map((l) => (
            <div key={l.risk}>
              <div className="mb-1 text-[11px] font-medium text-fg-3">{l.risk} risk</div>
              <ul className="space-y-1">
                {l.examples.map((e) => (
                  <li key={e} className="text-[12.5px] leading-snug text-fg-2">
                    {e}
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
