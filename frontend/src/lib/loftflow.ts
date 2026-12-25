// A project's LoftFlow (ADR 0009) and the editor's list operations on it. Each operation returns a new list of steps
// and keeps the fixed shape the backend checks: the Design step first, the Build, the check steps, the Code Review last.
import type { Avatar } from "./api";

export type StepKind = "design" | "build" | "check" | "final_review";
export type StepRole = { role: string; label?: string };
export type FlowStep = { kind: StepKind; roles: StepRole[]; on: boolean };
/** A role a step can have, as the user sees it, with the agents a Delivery wakes in it by the team rule (null: a step
 *  skips it): the first one's `id` and face, every one's name and every one's id in `ids`. When they depend on the
 *  group delivering, `agent` has every group's (each name with its group) and `groups` each group's. */
export type FlowAgent = { id: string; ids: string[]; name: string; avatar: Avatar };
export type FlowRole = { role: string; label: string; agent: FlowAgent | null; groups?: { group: string; agent: FlowAgent | null }[] | null };
/** `note`: an approved Lead's proposal's reason (`by` is "lead"). */
export type FlowLogEntry = { at: string; by: string; before: { steps: FlowStep[] } | null; after: { steps: FlowStep[] } | null; note?: string };
/** `lead`: the project's Lead, who drafts a flow from a description (none: the describe box says so). */
export type LoftFlowView = { project: string; flow: { steps: FlowStep[] }; default: boolean; log: FlowLogEntry[]; roles: FlowRole[]; lead?: { id: string; name: string; avatar: Avatar } | null };

/** The roles a check step takes. */
export const CHECK_ROLES = ["qa", "security", "designer", "code_reviewer"];

const NAME: Record<StepKind, string> = { design: "Design", build: "Build", check: "Check", final_review: "Code Review" };

export const stepName = (s: FlowStep) => NAME[s.kind];

/** The first and last index check steps can take: right after the Build, up to before the Code Review. */
export function checkRange(steps: FlowStep[]): [number, number] {
  const first = steps.findIndex((s) => s.kind === "build") + 1;
  const end = steps[steps.length - 1]?.kind === "final_review" ? steps.length - 2 : steps.length - 1;
  return [first, end];
}

const at = (steps: FlowStep[], i: number, f: (s: FlowStep) => FlowStep) => steps.map((s, j) => (j === i ? f(s) : s));
/** The Design step, off: the Designer only on UI tickets. */
export const DESIGN: FlowStep = { kind: "design", roles: [{ role: "designer", label: "ui" }], on: false };

/** Turns the Design step on or off; turned on in a flow with none (a proposal dropped it), it goes back first. */
export const setDesign = (steps: FlowStep[], on: boolean): FlowStep[] =>
  steps.some((s) => s.kind === "design") ? steps.map((s) => (s.kind === "design" ? { ...s, on } : s)) : on ? [{ ...DESIGN, on }, ...steps] : steps;

/** Moves the check step at `from` to `to`, kept among the check steps. */
export function moveStep(steps: FlowStep[], from: number, to: number): FlowStep[] {
  const [first, last] = checkRange(steps);
  if (steps[from]?.kind !== "check") return steps;
  to = Math.min(Math.max(to, first), last);
  const next = [...steps];
  next.splice(to, 0, ...next.splice(from, 1));
  return next;
}

/** Removes a check step or the Code Review; the Design and the Build stay. */
export const removeStep = (steps: FlowStep[], i: number) => (steps[i] && ["check", "final_review"].includes(steps[i].kind) ? steps.filter((_, j) => j !== i) : steps);

/** A new check step after the others, starting with `role`, so a step is never empty. */
export function addCheckStep(steps: FlowStep[], role: string): FlowStep[] {
  const [, last] = checkRange(steps);
  const next = [...steps];
  next.splice(last + 1, 0, { kind: "check", roles: [{ role }], on: true });
  return next;
}

export const addFinalReview = (steps: FlowStep[]): FlowStep[] =>
  steps.some((s) => s.kind === "final_review") ? steps : [...steps, { kind: "final_review", roles: [{ role: "code_reviewer" }], on: true }];

export const addRole = (steps: FlowStep[], i: number, role: string) =>
  at(steps, i, (s) => (s.roles.some((r) => r.role === role) ? s : { ...s, roles: [...s.roles, { role }] }));

/** Removes `role` from the check step at `i`; its last role removes the step. */
export function removeRole(steps: FlowStep[], i: number, role: string): FlowStep[] {
  if (steps[i]?.kind !== "check") return steps;
  const roles = steps[i].roles.filter((r) => r.role !== role);
  return roles.length ? at(steps, i, (s) => ({ ...s, roles })) : removeStep(steps, i);
}

/** Limits `role` in the step at `i` to tickets labelled `label`; none runs it on every ticket. */
export const setLabel = (steps: FlowStep[], i: number, role: string, label: string | null) =>
  at(steps, i, (s) => ({ ...s, roles: s.roles.map((r) => (r.role !== role ? r : label ? { role, label } : { role })) }));

/** The roles a step can still take: the check roles not in it yet. */
export const missingRoles = (step: FlowStep | null) => CHECK_ROLES.filter((r) => !step?.roles.some((x) => x.role === r));

/** A flow as JSON with each object's keys sorted: the server sends them in another order than the app writes them. */
const canon = (v: unknown) =>
  JSON.stringify(v, (_, x) => (x && typeof x === "object" && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort(([a], [b]) => (a < b ? -1 : 1))) : x));
/** Whether two flows (or steps) are the same, whatever order their keys come in. */
export const same = (a: unknown, b: unknown) => canon(a) === canon(b);

/** What one change did, as "added Designer to Check": the editor saves one change at a time. A template that changes
 *  more than one part of the flow (the Design step, the check steps, the Code Review) is "used the Quick template". */
export function describeChange(before: FlowStep[], after: FlowStep[], roleName: (role: string) => string = (r) => r): string {
  const list = (s: FlowStep) => s.roles.map((r) => roleName(r.role)).join(", ");
  const design = (f: FlowStep[]) => f.find((s) => s.kind === "design")?.on ?? false;
  const review = (f: FlowStep[]) => f.some((s) => s.kind === "final_review");
  const checks = (f: FlowStep[]) => f.filter((s) => s.kind === "check");
  const template = templateOf(after);
  const parts = [design(before) !== design(after), review(before) !== review(after), !same(checks(before), checks(after))].filter(Boolean).length;
  if (template && parts > 1) return `used the ${template.name} template`;
  if (design(before) !== design(after)) return `turned the Design step ${design(after) ? "on" : "off"}`;
  if (review(before) !== review(after)) return review(after) ? "added the Code Review" : "removed the Code Review";
  const b = before.filter((s) => s.kind === "check");
  const a = after.filter((s) => s.kind === "check");
  const differs = (i: number) => !same(b[i], a[i]);
  const without = (f: FlowStep[], i: number) => f.filter((_, j) => j !== i);
  if (a.length === b.length + 1) {
    const i = a.findIndex((_, j) => differs(j));
    if (same(without(a, i), b)) return `added a check step with ${list(a[i])}`;
  }
  if (a.length === b.length - 1) {
    const i = b.findIndex((_, j) => differs(j));
    if (same(without(b, i), a)) return `removed the check step with ${list(b[i])}`;
  }
  if (a.length === b.length) {
    const sorted = (f: FlowStep[]) => f.map(canon).sort();
    if (same(sorted(a), sorted(b)) && !same(a, b)) return "reordered the check steps";
    const i = a.findIndex((_, j) => differs(j));
    if (i >= 0 && same(without(a, i), without(b, i))) {
      const added = a[i].roles.filter((r) => !b[i].roles.some((x) => x.role === r.role));
      const removed = b[i].roles.filter((r) => !a[i].roles.some((x) => x.role === r.role));
      if (added.length === 1 && !removed.length) return `added ${roleName(added[0].role)} to Check`;
      if (removed.length === 1 && !added.length) return `removed ${roleName(removed[0].role)} from Check`;
      const relabelled = a[i].roles.find((r) => b[i].roles.some((x) => x.role === r.role && x.label !== r.label));
      if (relabelled && !added.length && !removed.length) {
        return relabelled.label ? `put ${roleName(relabelled.role)} in Check only on ${relabelled.label} tickets` : `put ${roleName(relabelled.role)} in Check on every ticket`;
      }
    }
  }
  return template ? `used the ${template.name} template` : "changed the LoftFlow";
}

/** A line of the change log: who did what. */
export function changeLine(e: FlowLogEntry, roleName?: (role: string) => string): string {
  if (e.by === "lead") return `Lead's proposal, approved by you: "${e.note ?? ""}"`;
  const who = e.by === "user" ? "You" : e.by;
  return `${who} ${describeChange(e.before?.steps ?? [], e.after?.steps ?? [], roleName)}`;
}

/** A Lead's proposed LoftFlow, as its Needs you item carries it: the flow now, the proposed one, and whether the user
 *  changed the flow after the Lead proposed. */
export type FlowProposal = { id: number; project: string; now: { steps: FlowStep[] }; proposed: { steps: FlowStep[] }; stale: boolean; roles: FlowRole[]; lead_avatar: Avatar | null };

/** The steps a read-only list shows: those that run (the Design step only when it's on). */
export const runningSteps = (steps: FlowStep[]) => steps.filter((s) => s.on);

// ---- The agent graph (#1032): the flow as rows top to bottom, one node per role. ----

/** Beside a Lead's proposal: what it does to a node or a whole step. */
export type Mark = "new" | "changed" | "removed";
export type GraphRole = { role: string; label?: string; mark?: Mark };
/** A row of the graph: one step. `on` false: a ghost node (the Design step off or gone, or no Code Review). `n` counts the
 *  check steps (0 for the others); `mark` is a whole step's, on a check frame or a single node. */
export type GraphRow = { kind: StepKind; n: number; on: boolean; roles: GraphRole[]; mark?: Mark };

const CODE_REVIEW: FlowStep = { kind: "final_review", roles: [{ role: "code_reviewer" }], on: false };

/** The rows of a flow: its steps in order, a ghost Design step first when it has none and a ghost Code Review last. */
export function graphRows(steps: FlowStep[]): GraphRow[] {
  let n = 0;
  const rows = steps.map((s): GraphRow => ({ kind: s.kind, n: s.kind === "check" ? n++ : 0, on: s.on, roles: s.roles.map((r) => ({ ...r })) }));
  const design: GraphRow[] = steps.some((s) => s.kind === "design") ? [] : [{ kind: "design", n: 0, on: false, roles: DESIGN.roles }];
  const review: GraphRow[] = steps.some((s) => s.kind === "final_review") ? [] : [{ kind: "final_review", n: 0, on: false, roles: CODE_REVIEW.roles }];
  return [...design, ...rows, ...review];
}

/** The proposed flow's rows marked against the flow now. A check step is matched to one now with the same roles (it
 *  moved: Changed on the frame), else to the next one left in order (its roles New, Removed or, with another label,
 *  Changed); a step with no match is New, and a step the proposal drops is drawn Removed in its old place. The Design
 *  step turned on or off is Changed; the Code Review added is New, dropped Removed. */
export function proposalRows(now: FlowStep[], proposed: FlowStep[]): GraphRow[] {
  const set = (s: FlowStep) => s.roles.map((r) => r.role).sort().join();
  const before = now.filter((s) => s.kind === "check");
  const after = proposed.filter((s) => s.kind === "check");
  const pair = new Map<number, number>();
  after.forEach((s, i) => {
    const j = before.findIndex((b, k) => ![...pair.values()].includes(k) && set(b) === set(s));
    if (j >= 0) pair.set(i, j);
  });
  after.forEach((_, i) => {
    if (pair.has(i)) return;
    const j = before.findIndex((_, k) => ![...pair.values()].includes(k));
    if (j >= 0) pair.set(i, j);
  });
  const checks: GraphRow[] = after.map((s, i) => {
    const j = pair.get(i);
    if (j === undefined) return { kind: "check", n: i, on: true, roles: s.roles.map((r) => ({ ...r })), mark: "new" };
    const was = before[j];
    const roles = s.roles.map((r): GraphRole => {
      const old = was.roles.find((x) => x.role === r.role);
      return { ...r, mark: !old ? "new" : old.label !== r.label ? "changed" : undefined };
    });
    const gone = was.roles.filter((r) => !s.roles.some((x) => x.role === r.role)).map((r): GraphRole => ({ ...r, mark: "removed" }));
    return { kind: "check", n: i, on: true, roles: [...roles, ...gone], mark: set(was) === set(s) && i !== j ? "changed" : undefined };
  });
  before.forEach((s, j) => {
    if (![...pair.values()].includes(j)) checks.splice(Math.min(j, checks.length), 0, { kind: "check", n: -1, on: true, roles: s.roles.map((r) => ({ ...r })), mark: "removed" });
  });
  const rows: GraphRow[] = [];
  let pushed = false;
  for (const s of proposed) {
    if (s.kind === "check") {
      if (!pushed) rows.push(...checks);
      pushed = true;
      continue;
    }
    const was = now.find((x) => x.kind === s.kind);
    const mark: Mark | undefined = !was && s.kind !== "build" ? "new" : s.kind === "design" && was && was.on !== s.on ? "changed" : undefined;
    rows.push({ kind: s.kind, n: 0, on: s.on, roles: s.roles.map((r) => ({ ...r, mark })) });
  }
  if (!pushed) rows.splice(rows.findIndex((r) => r.kind === "final_review") < 0 ? rows.length : rows.findIndex((r) => r.kind === "final_review"), 0, ...checks);
  // A dropped Design step stays in its place, marked removed.
  const design = now.find((s) => s.kind === "design");
  if (design && !proposed.some((s) => s.kind === "design")) rows.unshift({ kind: "design", n: 0, on: design.on, roles: design.roles.map((r) => ({ ...r, mark: "removed" })) });
  if (!proposed.some((s) => s.kind === "final_review")) {
    const was = now.find((s) => s.kind === "final_review");
    rows.push(was ? { kind: "final_review", n: 0, on: true, roles: was.roles.map((r) => ({ ...r, mark: "removed" })) } : { kind: "final_review", n: 0, on: false, roles: CODE_REVIEW.roles });
  }
  return rows;
}

/** A label condition in words, as its edge says it: "UI tickets only" for `ui`, else the label as the repo spells it. */
export const labelWords = (label: string) => `${label === "ui" ? "UI" : label} tickets only`;

// ---- The flow in plain words (#1049): one sentence per step, from the flow's data. ----

/** A sentence's pieces: words, and a label shown as a chip. */
export type PlainPart = string | { label: string };
/** One step in plain words. `n`: its number among the steps that are on (0 when off). `skipped`: a line per role
 *  nobody on the team has, left out of the sentence. */
export type PlainStep = { kind: StepKind; name: string; on: boolean; n: number; text: PlainPart[]; skipped: string[] };

/** Roles named as a person ("the Designer"); the others read as a team ("QA", "Security"). */
const PERSON = ["dev", "designer", "code_reviewer"];
const upper = (s: string) => s[0].toUpperCase() + s.slice(1);
const and = (names: string[]) => (names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`);

/** The flow as the "In plain words" list says it: every step in order, those switched off (the Design step, no Code
 *  Review) dimmed with what that means, each check step saying who reviews what, and always who looks at the screens. */
export function plainWords(steps: FlowStep[], roles: FlowRole[]): PlainStep[] {
  const role = (r: string) => roles.find((x) => x.role === r);
  const who = (r: string) => (PERSON.includes(r) ? "the " : "") + (role(r)?.label ?? r);
  const has = (r: string) => !!role(r)?.agent;
  const skippedOf = (s: FlowStep) => s.roles.filter((r) => !has(r.role)).map((r) => `${upper(who(r.role))} is skipped: no agent on this team has that role.`);
  // "UI tickets", or "tickets labelled <chip>".
  const tickets = (label: string): PlainPart[] => (label === "ui" ? ["UI tickets"] : ["tickets labelled ", { label }]);
  const verb = (names: string[], one: string, many: string) => `${and(names)} ${names.length > 1 ? many : one}`;

  // A flow with no Design step reads like one with it off, as the graph draws its ghost.
  const design = steps.find((s) => s.kind === "design") ?? DESIGN;
  // Mockups only get drawn when the Design step is on and someone on the team has its role.
  const mockups = design.on && design.roles.some((r) => has(r.role));
  const checks = steps.filter((s) => s.kind === "check");
  const review = steps.find((s) => s.kind === "final_review");
  // A step only checks or reads when someone on the team has one of its roles: Build and the fail line go by those.
  const checked = checks.some((s) => s.roles.some((r) => has(r.role)));
  const reads = !!review && review.roles.some((r) => has(r.role));
  const designerChecks = checks.some((s) => s.roles.some((r) => r.role === "designer" && has(r.role)));
  const fail = " A fail sends it back to the Dev.";

  const check = (s: FlowStep, k: number): PlainPart[] => {
    const on = s.roles.filter((r) => has(r.role));
    const clauses: PlainPart[][] = [];
    const every = on.filter((r) => !r.label && r.role !== "designer").map((r) => who(r.role));
    if (every.length) clauses.push([verb(every, "reviews", "review") + " each ticket after it's built"]);
    const labels = [...new Set(on.filter((r) => r.label && r.role !== "designer").map((r) => r.label!))];
    for (const l of labels) clauses.push([verb(on.filter((r) => r.label === l && r.role !== "designer").map((r) => who(r.role)), "reviews ", "review "), ...tickets(l)]);
    const designer = on.find((r) => r.role === "designer");
    if (designer) clauses.push(designer.label ? ["the Designer reviews the built screens of ", ...tickets(designer.label)] : ["the Designer reviews the built screens"]);
    if (!clauses.length) return ["No agent on this team does this check."];
    // Each clause starts with words: the first gets the capital, or "Then" after another check step.
    const [[head, ...tail], ...rest] = clauses;
    const parts: PlainPart[] = [k > 0 ? `Then ${head}` : upper(head as string), ...tail, ...rest.flatMap((c, i) => [i === rest.length - 1 ? ", and " : ", ", ...c])];
    // Who looks at the screens, said once, on the first check step.
    const screens = k > 0 || designerChecks ? "" : mockups && checks.some((c) => c.roles.some((r) => r.role === "qa" && has("qa"))) ? ` ${upper(who("qa"))} checks the screens against the approved mockups.` : " Nobody reviews the screens.";
    return [...parts, "." + screens + fail];
  };

  const out: Omit<PlainStep, "n">[] = [];
  const label = design.roles[0]?.label;
  out.push({
    kind: "design", name: stepName(design), on: design.on, skipped: design.on ? skippedOf(design) : [],
    text: mockups ? ["The Designer draws the mockups for ", ...(label ? tickets(label) : ["every ticket"]), ". You approve them before the Dev builds."] : ["No mockups: the Dev builds from the ticket."],
  });
  const build = steps.find((s) => s.kind === "build");
  if (build) {
    const then = checked ? "The Dev builds the ticket and opens it for review." : reads ? "The Dev builds the ticket. Nothing checks it before the Code Review." : "The Dev builds the ticket. Nothing checks it before it's ready to merge.";
    out.push({ kind: "build", name: stepName(build), on: true, skipped: skippedOf(build), text: [then] });
  }
  checks.forEach((s, k) => out.push({ kind: "check", name: stepName(s), on: true, skipped: skippedOf(s), text: check(s, k) }));
  out.push(
    review
      ? { kind: "final_review", name: stepName(review), on: true, skipped: skippedOf(review), text: [reads ? `The Code reviewer reads the whole change once every ticket is done.${checked ? "" : fail}` : "Nobody reads the whole change before it's ready to merge."] }
      : { kind: "final_review", name: NAME.final_review, on: false, skipped: [], text: ["Nobody reads the whole change before it's ready to merge."] },
  );
  let n = 0;
  return out.map((s) => ({ ...s, n: s.on ? ++n : 0 }));
}

/** Where the Designer works in a flow, one line per job it has: before the build (the Design step on) and after it
 *  (in a check step). */
export function designerJobs(steps: FlowStep[]): { kind: "design" | "check"; text: string; does: string }[] {
  const of = (label?: string) => (label === "ui" ? " of UI tickets" : label ? ` of tickets labelled ${label}` : "");
  const design = steps.find((s) => s.kind === "design" && s.on)?.roles.find((r) => r.role === "designer");
  const check = steps.filter((s) => s.kind === "check").flatMap((s) => s.roles).find((r) => r.role === "designer");
  return [
    ...(design ? [{ kind: "design" as const, text: "Before the build:", does: `draws the mockups for ${design.label === "ui" ? "UI tickets" : design.label ? `tickets labelled ${design.label}` : "every ticket"}.` }] : []),
    ...(check ? [{ kind: "check" as const, text: "After the build:", does: `reviews the built screens${of(check.label)}.` }] : []),
  ];
}

/** Where design happens in a flow, in one line: a template card's "Design" line. */
export function designWords(steps: FlowStep[]): string {
  const mockups = steps.some((s) => s.kind === "design" && s.on);
  const checks = steps.some((s) => s.kind === "check" && s.roles.some((r) => r.role === "designer"));
  if (mockups) return checks ? "Mockups first, then the Designer reviews the built screens." : "Mockups first, then QA checks the screens against them.";
  return checks ? "The Designer reviews the built screens." : "No mockups, and nobody reviews the screens.";
}

// ---- Starting a flow (#1033): a template, or a description the Lead drafts from. ----

/** A ready-made flow the start screen offers. `badge`: the chip beside its name. */
export type Template = { name: string; does: string; badge?: string; steps: FlowStep[] };
const design = (on: boolean): FlowStep => ({ ...DESIGN, on });
const BUILD: FlowStep = { kind: "build", roles: [{ role: "dev" }], on: true };
const CHECKS: FlowStep = { kind: "check", roles: [{ role: "qa" }, { role: "security" }, { role: "designer", label: "ui" }], on: true };
const REVIEW: FlowStep = { kind: "final_review", roles: [{ role: "code_reviewer" }], on: true };

export const TEMPLATES: Template[] = [
  { name: "Quick", does: "The Dev builds, one reviewer looks.", steps: [design(false), BUILD, REVIEW] },
  { name: "Careful", does: "Three checks at once, then a final look.", badge: "Most teams", steps: [design(false), BUILD, CHECKS, REVIEW] },
  { name: "Full team", does: "Design first, then everyone checks.", steps: [design(true), BUILD, CHECKS, REVIEW] },
];

/** The template `steps` is, if it is one. */
export const templateOf = (steps: FlowStep[]) => TEMPLATES.find((t) => same(t.steps, steps)) ?? null;

/** Whether a template would replace work of the user's: a flow they saved that isn't a template. */
export const asksFirst = (view: LoftFlowView, steps: FlowStep[]) => !view.default && !templateOf(steps);
