/** A Billing account's GitHub Actions minutes against its Included usage, as Settings and a project's page show them. */

export type PlanName = "free" | "team" | "enterprise" | "other";

/** The plans the user can pick, with their Included usage in Linux minutes and dollars; `other` takes its minutes. */
export const PLANS: { plan: Exclude<PlanName, "other">; label: string; minutes: number; dollars: number }[] = [
  { plan: "free", label: "Free", minutes: 2_000, dollars: 12 },
  { plan: "team", label: "Team or Pro", minutes: 3_000, dollars: 18 },
  { plan: "enterprise", label: "Enterprise", minutes: 50_000, dollars: 300 },
];

/** A plan's name as the user reads it: "Team or Pro", "Other". */
export function planLabel(plan: PlanName): string {
  return PLANS.find((p) => p.plan === plan)?.label ?? "Other";
}

/** What lets Loft's token read a Billing account's plan and minutes: `admin:org` (on an org the user owns) and
 *  `read:user`. Loft doesn't run it: it opens the browser. */
export const ESTIMATE_COMMAND = "gh auth refresh -s admin:org,read:user";

/** How far `minutes` are into `included` minutes, in percent. */
export function usagePercent(minutes: number, included: number): number {
  return included > 0 ? (minutes / included) * 100 : 0;
}

/** A percent as a line shows it: "<1" for a sliver, else whole. */
export function percentText(pct: number): string {
  return pct > 0 && pct < 1 ? "<1" : String(Math.round(pct));
}

/** The bar's color: past the 90% line bad, past 70% a warning, else good, like the Needs you warnings. */
export function usageTone(percent: number): "bg-bad" | "bg-warn" | "bg-good" {
  return percent >= 90 ? "bg-bad" : percent >= 70 ? "bg-warn" : "bg-good";
}

/** An `other` plan's minutes field as the API takes it: a whole number from 1 to 1,000,000; `undefined` when it isn't
 *  one, so the field goes back to the saved plan. */
export function parseMinutes(text: string): number | undefined {
  const t = text.trim().replace(/[,._\s]/g, "");
  if (!/^\d+$/.test(t)) return undefined;
  const n = Number(t);
  return n >= 1 && n <= 1_000_000 ? n : undefined;
}

/** "$18", or "$12.84" with cents when there are some. */
export function dollarsText(usd: number): string {
  const whole = Math.abs(usd - Math.round(usd)) < 0.005;
  return `$${usd.toLocaleString("en-US", { minimumFractionDigits: whole ? 0 : 2, maximumFractionDigits: whole ? 0 : 2 })}`;
}

/** "2,140 of 3,000 min ($12.84 of $18)". */
export function usageLine(minutes: number, dollars: number, included: { minutes: number; dollars: number }): string {
  return `${minutes.toLocaleString("en-US")} of ${included.minutes.toLocaleString("en-US")} min (${dollarsText(dollars)} of ${dollarsText(included.dollars)})`;
}

/** What happens once the Included usage is used up, as the org's Actions budget says: "when used up, the CI stops"
 *  or "when used up, GitHub charges up to $50"; empty without a budget read. */
export function limitLine(budget: { stops: boolean; dollars: number } | null | undefined): string {
  if (!budget) return "";
  return budget.stops ? "when used up, the CI stops" : `when used up, GitHub charges up to ${dollarsText(budget.dollars)}`;
}

/** The calendar day `t` falls on in `timeZone` (the browser's when undefined), as days since 1970. */
function dayNumber(t: Date, timeZone?: string): number {
  const parts = new Intl.DateTimeFormat("en-US", { timeZone, year: "numeric", month: "numeric", day: "numeric" }).formatToParts(t);
  const n = (type: string) => Number(parts.find((p) => p.type === type)?.value);
  return Math.round(Date.UTC(n("year"), n("month") - 1, n("day")) / 86_400_000);
}

/** When the Included usage resets, in `timeZone` (the browser's when undefined): "resets Dec 1 (in 2 days)", with the
 *  time when it isn't midnight there ("resets Nov 30, 9:00 PM (tomorrow)"). */
export function resetLine(resetsAt: string, now: Date = new Date(), timeZone?: string): string {
  const at = new Date(resetsAt);
  if (Number.isNaN(at.getTime())) return "";
  const clock = new Intl.DateTimeFormat("en-US", { timeZone, hour: "numeric", minute: "numeric", hourCycle: "h23" }).formatToParts(at);
  const midnight = clock.filter((p) => p.type === "hour" || p.type === "minute").every((p) => Number(p.value) % 24 === 0);
  const when = at.toLocaleString("en-US", { timeZone, month: "short", day: "numeric", ...(midnight ? {} : { hour: "numeric", minute: "2-digit" }) });
  const days = dayNumber(at, timeZone) - dayNumber(now, timeZone);
  const left = days <= 0 ? "today" : days === 1 ? "tomorrow" : `in ${days} days`;
  // Newer ICU puts a narrow no-break space before AM/PM.
  return `resets ${when.replace(/\u202f/g, " ")} (${left})`;
}

/** "November 2026" for `2026-11`. */
export function monthName(month: string): string {
  const [y, m] = month.split("-").map(Number);
  if (!y || !m) return month;
  return new Date(Date.UTC(y, m - 1, 1)).toLocaleString("en-US", { month: "long", year: "numeric", timeZone: "UTC" });
}
