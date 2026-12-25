import type { UpdateStatus } from "./api";

/** The Restart button is off while agents run, and while a restart is under way (`busy`: its request is out, or it was
 *  sent and no status has said how it went yet, see `endsSent`). */
export function restartDisabled(s: Pick<UpdateStatus, "running_agents">, busy: boolean): boolean {
  return busy || s.running_agents > 0;
}

type Sent = Pick<UpdateStatus, "phase" | "why" | "error">;

/** Whether a status read that began at `readAt` (ms) ends a restart whose request returned at `sentAt`: the status
 *  changed since `previous`, or it says the restart failed. A second failure with the same reason changes nothing, and
 *  the server answers the request ~300 ms before its exec fails, so only a read that began a second after the request
 *  returned counts: one in flight at the click, or right after it, still holds the old status. Restart stays off until
 *  then, so a double click sends one restart (#1106, as the Mac's LoftUpdate.endsSent). */
export function endsSent(s: Sent, previous: Sent, sentAt: number, readAt: number): boolean {
  if (readAt < sentAt + 1000) return false;
  const changed = s.phase !== previous.phase || (s.why ?? null) !== (previous.why ?? null) || (s.error ?? null) !== (previous.error ?? null);
  return changed || (s.why?.startsWith("restart failed") ?? false);
}

/** "; 3 new runs wait for it": the work held while the build waits for the runs to end, which starts after the restart. */
export function heldRuns(held = 0): string {
  return held > 0 ? `; ${held} new run${held === 1 ? " waits" : "s wait"} for it` : "";
}

/** What a held restart says, and for a sweep or a clean the Settings → This Mac → Disk link that opens that run's live log. */
export function heldRestart(what: NonNullable<UpdateStatus["before_restart"]>["what"], runs = 0, held = 0): { text: string; log: string | null } {
  if (what === "runs") return { text: `Waiting for ${runs} run${runs === 1 ? "" : "s"} to finish before restarting${heldRuns(held)}`, log: null };
  const text = { sweeping: "Sweeping workspaces before the restart", sweep: "Waiting for a sweep before the restart", clean: "Waiting for a clean before the restart" }[what];
  return { text, log: `/settings/mac?log=${what === "clean" ? "clean" : "sweep"}#workspaces` };
}

/** The wait to show in the navbar, in any phase: after a normal update it is still `updating` while the restart waits. */
export function restartHeld(s: Pick<UpdateStatus, "before_restart"> & Partial<Pick<UpdateStatus, "running_agents" | "held_runs">>): { text: string; log: string | null; since: string } | null {
  return s.before_restart ? { ...heldRestart(s.before_restart.what, s.running_agents, s.held_runs ?? 0), since: s.before_restart.since } : null;
}
