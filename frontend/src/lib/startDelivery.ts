/** The Start delivery button's label: while the request runs (it can take several GitHub calls) it says so. */
export function startDeliveryLabel(pending: boolean): string {
  return pending ? "Starting delivery…" : "Start delivery";
}

/** The Start delivery button's hover text on an end card: a spec starts its first ready ticket; a standalone ticket on
 *  GitHub gets its branch and draft PR first; one kept in Loft (a Loft issue, no number on GitHub) is named by title. */
export function startDeliveryTitle(d: { spec: number; standalone?: boolean; local?: boolean }, ticketTitle?: string): string {
  if (d.standalone && d.local) return `Starts “${ticketTitle || "the ticket"}” on the team's Dev.`;
  if (d.standalone) return `Opens #${d.spec}'s branch and draft PR and starts it on the team's Dev.`;
  return `Starts spec #${d.spec}'s first ready ticket on the team's Dev.`;
}

/** The groups Start delivery asks the user to pick from: when agents of more than one group work in the project and
 *  nobody planned it (`groups` on the Delivery's read). Null when Start just starts. */
export function startGroups(d: { groups?: string[] } | null | undefined): string[] | null {
  return d?.groups && d.groups.length > 1 ? d.groups : null;
}

/** What Start delivery does next, with `group` the one picked so far: ask which group delivers it, warn that some
 *  tickets wait on another spec (`waits_on`), or start. */
export function startStep(d: { groups?: string[]; waits_on?: unknown[] } | null | undefined, group: string | null): "group" | "warn" | "start" {
  if (startGroups(d) && !group) return "group";
  return d?.waits_on?.length ? "warn" : "start";
}

/** The group choice's question, for a spec or a standalone ticket of `project`. `named` (like `owner/repo#156`) names
 *  it when it isn't the one on screen, as for Start … first in the waits-on warning. */
export function groupChoiceText(project: string, groups: string[], what: "spec" | "ticket", named?: string): string {
  const it = named ?? `this ${what}`;
  return `Agents of ${groups.length} groups work in ${project}. Which one delivers ${it}? Its Lead and Devs build ${what === "spec" ? (named ? "its tickets" : "the tickets") : "it"} and its reviewers check ${what === "spec" ? "them" : "it"}.`;
}
