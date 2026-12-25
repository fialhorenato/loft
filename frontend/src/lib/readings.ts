/** The top bar's readings (session, week, RAM, temperature), shown as meters in the bar or as rows in its status menu. */
import type { SystemReading, Usage } from "./api.ts";
import { resetText } from "./usage.ts";

/** One reading: its label, its value as shown, the meter's fill (none for the temperature), a status tone when it's
 *  high, and the lines of its tooltip. */
export type Reading = { key: string; label: string; value: string; pct: number | null; tone: "warn" | "bad" | null; tip: string[] };

const usageTone = (p: number) => (p >= 90 ? "bad" : p >= 75 ? "warn" : null);
const memTone = (l: SystemReading["mem_level"]) => (l === "critical" ? "bad" : l === "high" ? "warn" : null);
const tempTone = (l: SystemReading["level"]) => (l === "hot" ? "bad" : l === "warm" ? "warn" : null);
const gb = (bytes: number) => Math.round(bytes / 2 ** 30);

/** The readings there are, in order. Each is left out where it can't be read; Claude usage that failed is one "—". */
export function readingsOf(u: Usage | null, r: SystemReading | null, now: number): Reading[] {
  const out: Reading[] = [];
  // Hidden for anything unexpected (e.g. an older backend without /api/usage serves index.html).
  if (u && Array.isArray(u.windows)) {
    if (u.error) {
      out.push({ key: "usage", label: "Usage", value: "—", pct: null, tone: null, tip: [`Claude usage unavailable: ${u.error}`] });
    } else {
      for (const key of ["five_hour", "seven_day"]) {
        const w = u.windows.find((w) => w.key === key);
        if (!w) continue;
        const pct = Math.round(w.percent);
        const label = key === "five_hour" ? "Session" : "Week";
        out.push({ key, label, value: `${pct}%`, pct, tone: usageTone(w.percent), tip: [`${w.label.charAt(0).toUpperCase() + w.label.slice(1)}: ${pct}% used`, resetText(w.resets_at, now)] });
      }
    }
  }
  if (r?.mem_used_bytes != null && r.mem_total_bytes) {
    const pct = Math.round((r.mem_used_bytes / r.mem_total_bytes) * 100);
    out.push({ key: "ram", label: "RAM", value: `${pct}%`, pct, tone: memTone(r.mem_level), tip: [`Memory used ${(r.mem_used_bytes / 2 ** 30).toFixed(1)} of ${gb(r.mem_total_bytes)} GB`, "Sampled every 30 s"] });
  }
  if (r?.cpu_temp_c != null) {
    out.push({ key: "temp", label: "Temp", value: `${Math.round(r.cpu_temp_c)}°`, pct: null, tone: tempTone(r.level), tip: [`CPU ${r.cpu_temp_c.toFixed(1)} °C (hottest die sensor)`, "Sampled every 30 s"] });
  }
  return out;
}
