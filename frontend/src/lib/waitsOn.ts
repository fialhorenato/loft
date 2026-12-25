import type { WaitsOn } from "./api";
import { startGroups } from "./startDelivery.ts";

/** A spec to start first: its project (its repo from an older server), and the groups its Start asks the user to pick
 *  from, null when it just starts. */
export type StartFirst = { repo: string; spec: number; issueId: string; project: string; groups: string[] | null };

/** The specs to start first: each other spec that owns an open blocker and hasn't started, once. */
export function specsToStartFirst(waits: WaitsOn[] | undefined): StartFirst[] {
  const out: StartFirst[] = [];
  for (const { delivery: d } of waits ?? [])
    if (d && !d.started && d.issue_id && !out.some((o) => o.repo === d.repo && o.spec === d.spec))
      out.push({ repo: d.repo, spec: d.spec, issueId: d.issue_id, project: d.project || d.repo, groups: startGroups(d) });
  return out;
}
