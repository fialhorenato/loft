import type { PermissionRequest } from "./api.ts";

/** Where the user's answer leaves a probe or watch, when it isn't simply on or off: Loft waits for them to allow its
 * command, or turned it off because they denied it or didn't answer (`refused`). */
export function approvalNote(x: { enabled?: boolean; approved?: boolean; refused?: string | null }): string | null {
  if (x.enabled === false) return x.refused ? `not approved (${x.refused})` : null;
  return x.approved === false ? "waiting for you to allow its command" : null;
}

/** A new probe or watch command: allowing it is remembered for the agent (not "once"), but it's no saved rule either. */
export const remembersAllow = (req: Pick<PermissionRequest, "tool_name" | "source">): boolean => req.tool_name === "Probe" && req.source === "prompt";

/** Whether "Always allow" can save something. A Kill's rule is only ever one Loft made for a program it can name
 * (the backend checks it, and the answer can't post another), so an empty rule means none: only Allow once and Deny.
 * A change to the user's checkout (`Checkout`) and a new heartbeat probe or watch command (`Probe`) are only ever
 * allowed once: each new command is shown to the user. */
export function canAlwaysAllow(req: Pick<PermissionRequest, "tool_name" | "rule">): boolean {
  if (req.tool_name === "Checkout" || req.tool_name === "Probe") return false;
  return req.tool_name !== "Kill" || req.rule !== "";
}
