import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { api } from "../lib/api";
import { errorText, useAction } from "../lib/useAction";
import { cx } from "../lib/format";
import { fmtDateTime, relTime } from "../lib/time";
import { useWidth } from "../hooks/useWidth";
import { useMedia } from "../hooks/useMedia";
import {
  addCheckStep, addFinalReview, DESIGN, addRole, asksFirst, changeLine, describeChange, designerJobs, graphRows, labelWords, missingRoles, moveStep, plainWords,
  proposalRows, removeRole, removeStep, same, setDesign, setLabel, templateOf,
  type FlowRole, type FlowStep, type LoftFlowView, type Mark, type PlainStep, type StepKind, type Template,
} from "../lib/loftflow";
import { layout, type Box, type LaidNode, type LaidRow, type Layout } from "../lib/flowLayout";
import type { NeedsYouItem } from "../lib/needsYou";
import { SettingsCard } from "./SettingsCard";
import { Sticker } from "./Sticker";
import { ConfirmDialog, Dialog } from "./Dialog";
import { Describe, DraftingLine, Templates, type Drafting } from "./LoftFlowStart";
import { useServerEvents, type ServerEvent } from "../lib/events";
import { ErrorLine } from "./Callout";
import { clearToast, toast } from "./FloatingBar";
import { menuShift } from "../lib/tipPosition";
import { ArrowLeft, ChevronDown, X } from "lucide-react";
import { chipsByRole, eventWords, nodeStates, sentToYou, type NodeState, type Tone } from "../lib/loftflowLive";
import { LivePane, roleOfAgent, tookText, useFlowLive } from "./LoftFlowLive";
import { ElasticPill } from "./ElasticPill";
import { RunTimer } from "./RunTimer";

/** How many change lines show before Show all. */
const SHOWN_CHANGES = 5;
/** What the loading canvas sketches. */
const DEFAULT_FLOW: FlowStep[] = [
  DESIGN,
  { kind: "build", roles: [{ role: "dev" }], on: true },
  { kind: "check", roles: [{ role: "qa" }, { role: "security" }, { role: "designer", label: "ui" }], on: true },
  { kind: "final_review", roles: [{ role: "code_reviewer" }], on: true },
];
const MARK: Record<Mark, { word: string; text: string; border: string }> = {
  new: { word: "New", text: "text-info border-info/45", border: "border-info" },
  changed: { word: "Changed", text: "text-warn border-warn/45", border: "border-warn" },
  removed: { word: "Removed", text: "text-bad border-bad/45", border: "border-bad border-dashed" },
};
/** The line under a node's name, by role (the Designer in the Design step draws the mockups). */
const LINE: Record<string, string> = { dev: "Builds it", qa: "Tests it like a user", security: "Looks for holes", designer: "Reviews the screens", code_reviewer: "Reads the whole change" };
const lineOf = (kind: StepKind, role: string) => (kind === "design" ? "Draws the mockups" : LINE[role]);
const DOES: Record<string, string> = {
  qa: "Tries the change like a user would.",
  security: "Looks for ways the change could be misused.",
  designer: "Compares the built screens with the design.",
  code_reviewer: "Reads the whole change once every check has passed.",
  dev: "Writes the code and opens the pull request.",
};
const FAILS = "Back to the Dev. Then every check runs again.";
const SENT = "on this ticket. Every check ran again.";
// A ticket whose last round went to the user.
const TO_YOU = <><span className="font-medium text-warn">Too many rounds.</span> Waits for you.</>;
const DONE = { approve: "LoftFlow updated", reject: "Proposal rejected" };

/** What's tapped: a role's node (`role`) or a check frame's caption (`role` null), by its step's kind and, for a check
 *  step, which one (`n`), so it follows its step through a move. The ghosts of a Design step or Code Review the flow
 *  doesn't have are their `design` and `final_review`. */
type Picked = { kind: StepKind; n: number; role: string | null };
const pickKey = (p: Picked) => `${p.kind}:${p.n}:${p.role ?? ""}`;
const sentence = (s: string) => s[0].toUpperCase() + s.slice(1);
const listed = (names: string[]) => (names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`);

// Tailwind's xl: the panel sits beside the canvas at or above it, as a sheet below it. Under md (a phone), Live opens
// on the list of tickets.
const XL = "(min-width: 80rem)";
const MD = "(min-width: 48rem)";

/** The index in `steps` of the step a pick is about, or -1 (the Design step's or the Code Review's ghost, a step gone). */
function stepOf(steps: FlowStep[], p: Picked): number {
  if (p.kind !== "check") return steps.findIndex((s) => s.kind === p.kind);
  let n = -1;
  return steps.findIndex((s) => s.kind === "check" && ++n === p.n);
}

/** The project's LoftFlow in Project settings, drawn as its agent graph: how every ticket travels, top to bottom, one
 *  node per role with its sticker, the checks that run together in a frame, a label condition in words on its edge
 *  and the dashed red loop from a failed check back to the Dev. Tapping a node, a frame's caption or an edge's words
 *  opens its panel: beside the canvas at xl, a bottom sheet below. Every edit saves at once and offers Undo; a failed
 *  save puts the flow back and says why. A Lead's proposal waiting in Needs you takes the graph's place, read-only,
 *  with its New, Changed and Removed marks, until it's approved or rejected here.
 *  A flow never changed opens on the templates and "Describe how you want work checked" (#1033); later the templates
 *  open from the card's button and the box sits under the graph. A template over a flow the user changed asks first.
 *  A description wakes the project's Lead, and the graph says it's drafting until its proposal comes back marked. */
export function LoftFlowCard({ project }: { project: string }) {
  const [view, setView] = useState<LoftFlowView | null>(null);
  const [loadErr, setLoadErr] = useState<string | null>(null);
  const [steps, setSteps] = useState<FlowStep[]>([]);
  const [fail, setFail] = useState<string | null>(null);
  const [picked, setPicked] = useState<Picked | null>(null);
  // Opened from an edge's words: focus goes to "Checks".
  const [toChecks, setToChecks] = useState(false);
  const [proposal, setProposal] = useState<NeedsYouItem | null>(null);
  const [said, setSaid] = useState("");
  // The templates' section: open on a flow never changed, until the user closes it or picks one.
  const [start, setStart] = useState<boolean | null>(null);
  const [ask, setAsk] = useState<Template | null>(null);
  const [drafting, setDrafting] = useState<Drafting | null>(null);
  const xl = useMedia(XL);
  const phone = !useMedia(MD);
  const [mode, setMode] = useState<"edit" | "live">("edit");
  const canvas = useWidth<HTMLDivElement>();
  const shown = useRef<FlowStep[]>([]);
  shown.current = steps;
  const saving = useRef(false);

  const load = useCallback(() => {
    setView(null);
    setLoadErr(null);
    setProposal(null);
    api.loftflow(project).then((v) => (setView(v), setSteps(v.flow.steps))).catch((e) => setLoadErr(errorText(e)));
    // A Lead's proposal for this project, if one waits: it shows in the graph's place.
    api.needsYouList().then((l) => setProposal(l.items.find((i) => i.loftflow?.project === project) ?? null)).catch(() => {});
  }, [project]);
  useEffect(load, [load]);

  // An edit made while a save runs: it shows at once and saves right after (the latest one holds every edit before it).
  type Edit = { next: FlowStep[]; undo: string; prev: FlowStep[] };
  const waiting = useRef<Edit | null>(null);

  const send = useCallback(
    (e: Edit) => {
      saving.current = true;
      api
        .setLoftflow(project, e.next)
        .then((v) => {
          setView(v);
          // A later edit is still to save: keep showing it.
          if (waiting.current) return;
          setSteps(v.flow.steps);
          toast(e.undo, { label: "Undo", run: () => saveRef.current(e.prev) });
        })
        .catch((err) => {
          // Put back what was saved last: the edits waiting on this one go too.
          setSteps(e.prev);
          setFail(errorText(err));
          waiting.current = null;
        })
        .finally(() => {
          saving.current = false;
          const w = waiting.current;
          waiting.current = null;
          if (w) send(w);
        });
    },
    [project],
  );

  const roles = view?.roles ?? [];
  const role = (r: string): FlowRole => roles.find((x) => x.role === r) ?? { role: r, label: r, agent: null };
  const name = (r: string) => role(r).label;

  /** Shows `next` and saves it, after the save running if there is one; a failure or Undo puts back `prev`. */
  const save = (next: FlowStep[], prev = shown.current, say?: string) => {
    if (same(next, prev)) return;
    // An Undo still showing would put back the flow from before this edit too, so it goes.
    clearToast();
    setSteps(next);
    shown.current = next;
    setFail(null);
    const e = { next, undo: say ?? sentence(describeChange(prev, next, name)), prev };
    if (saving.current) waiting.current = e;
    else send(e);
  };
  const saveRef = useRef(save);
  saveRef.current = save;

  const live = mode === "live";
  const p = live ? null : (proposal?.loftflow ?? null);
  const rows = p ? proposalRows(p.now.steps, p.proposed.steps) : graphRows(view ? steps : DEFAULT_FLOW);
  const editable = !!view && !p && !live;
  const laid = canvas.width ? layout(rows, canvas.width, editable) : null;
  // The flow drawn, in plain words: a proposal's when one shows.
  const plain = view && <PlainWords steps={plainWords(p ? p.proposed.steps : steps, roles)} />;

  // A pick whose role or step is gone closes the panel.
  const at = picked ? stepOf(steps, picked) : -1;
  const open = editable && picked && (picked.kind === "final_review" || picked.kind === "design" || (at >= 0 && (picked.role === null || steps[at].roles.some((r) => r.role === picked.role)))) ? picked : null;
  useEffect(() => {
    if (picked && !open) setPicked(null);
  }, [picked, open]);

  const use = (t: Template) => (setAsk(null), setStart(false), save(t.steps, shown.current, `Used the ${t.name} template`));
  const pickTemplate = (t: Template) => (view && asksFirst(view, steps) ? setAsk(t) : use(t));

  // The Lead's draft: it's back when a new proposal for this project waits in Needs you. A run that ends without one
  // (after a moment, in case another run of the Lead's follows) stopped without a draft.
  const draftRef = useRef(drafting);
  draftRef.current = drafting;
  const idle = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(idle.current), []);
  const sendDraft = async (text: string) => {
    const { lead } = await api.draftLoftflow(project, text);
    setStart(false);
    setDrafting({ lead, since: new Date().toISOString(), before: proposal?.loftflow?.id ?? null });
  };
  const checkDraft = useCallback(
    (ended: boolean) => {
      const stop = (d: Drafting | null) => d && { ...d, failed: `${d.lead.name} stopped without a draft.` };
      api
        .needsYouList()
        .then((l) => {
          const d = draftRef.current;
          const item = l.items.find((i) => i.loftflow?.project === project);
          if (!d || d.failed) return;
          if (item && item.loftflow!.id !== d.before) {
            setDrafting(null);
            setProposal(item);
          } else if (ended) setDrafting(stop);
        })
        .catch(() => ended && setDrafting(stop));
    },
    [project],
  );
  useServerEvents(
    useCallback(
      (e: ServerEvent) => {
        const d = draftRef.current;
        if (!d || d.failed) return;
        if (e.type === "needs_you") checkDraft(false);
        if (e.type === "agent_updated" && e.agent.id === d.lead.id) {
          clearTimeout(idle.current);
          if (!e.agent.running) idle.current = setTimeout(() => checkDraft(true), 2000);
        }
      },
      [checkDraft],
    ),
  );

  const pick = (q: Picked, checks = false) => {
    setToChecks(checks);
    setPicked(q);
  };
  // Where focus goes once a removal has drawn: what opened the panel is gone.
  const [focusTo, setFocusTo] = useState<string | null>(null);
  useEffect(() => {
    if (!focusTo) return;
    (document.querySelector<HTMLElement>(focusTo) ?? document.querySelector<HTMLElement>("[data-add-step] button"))?.focus();
    setFocusTo(null);
  }, [focusTo]);
  /** `to`: where focus goes when what opened the panel is gone (a removed role or step), else back to it. */
  const close = useCallback((to?: string) => {
    if (to) setFocusTo(to);
    setPicked((was) => {
      // Back to what opened it (the sheet's dialog does this itself).
      if (!to && was && xl) requestAnimationFrame(() => document.querySelector<HTMLElement>(`[data-pick="${pickKey(was)}"]`)?.focus());
      return null;
    });
  }, [xl]);

  const panel = open && (
    <Panel
      steps={steps}
      picked={open}
      role={role}
      project={project}
      fail={fail}
      focusChecks={toChecks}
      save={save}
      onMove={(n) => (setPicked({ ...open, n }), setSaid(`Check moved to step ${n + 1} of ${steps.filter((s) => s.kind === "check").length}.`))}
      onClose={close}
    />
  );

  const starting = !!view && !p && (start ?? view.default);
  const current = templateOf(steps)?.name ?? null;
  const describe = view && <Describe lead={view.lead} start={starting} drafting={drafting} onSend={sendDraft} />;
  const templatesButton = view && !p && (
    <button type="button" className="btn shrink-0" aria-expanded={starting} onClick={() => setStart(!starting)}>
      {current ?? "Templates"}
      <ChevronDown aria-hidden className={cx("size-3.5 transition-transform", starting && "rotate-180")} />
    </button>
  );

  return (
    <SettingsCard
      wide
      stackAction
      title="LoftFlow"
      description={`How every ticket travels on this project.${p || live ? "" : " Tap anything to change it."}`}
      action={view && (
        <div className="flex shrink-0 flex-wrap items-center justify-end gap-2">
          {!live && templatesButton}
          <div role="group" aria-label="LoftFlow view" className="relative inline-flex shrink-0 items-center rounded-full border border-line bg-ink-900 p-0.5">
            <ElasticPill className="inset-y-0.5 bg-white/10" />
            {(["edit", "live"] as const).map((m) => (
              <button key={m} type="button" data-tab aria-pressed={mode === m} onClick={() => (setMode(m), setPicked(null))} className={cx("hit-44 rounded-full px-[13px] py-[3px] text-[12.5px] transition-colors", mode === m ? "text-fg" : "text-fg-3 hover:text-fg")}>
                {m === "edit" ? "Edit" : "Live"}
              </button>
            ))}
          </div>
        </div>
      )}
    >
      {loadErr ? (
        <div className="flex flex-wrap items-center gap-3">
          <p role="alert" className="min-w-0 flex-1 text-[13.5px] text-bad [overflow-wrap:anywhere]">Couldn't load the LoftFlow: {loadErr}.</p>
          <button type="button" className="btn" onClick={load}>Try again</button>
        </div>
      ) : (
        <>
          {live && view ? (
            <Live project={project} steps={steps} role={role} xl={xl} phone={phone} />
          ) : (
          <>
          {p && proposal && <ProposalBanner item={proposal} onDone={load} />}
          {drafting && !drafting.failed && <DraftingLine drafting={drafting} />}
          {starting && (
            <div data-start className="space-y-4">
              <Templates current={current} role={role} onPick={pickTemplate} />
              {describe}
            </div>
          )}
          <div className="border-line max-sm:-mx-5 max-sm:border-y sm:rounded-xl sm:border xl:grid xl:grid-cols-[minmax(0,1fr)_320px]">
            <div
              ref={canvas.ref}
              aria-busy={!view || undefined}
              aria-label={!view ? "Loading the LoftFlow" : undefined}
              className="relative bg-ink-900 bg-[radial-gradient(rgba(255,255,255,.08)_1px,transparent_1.3px)] bg-[length:22px_22px] sm:rounded-xl xl:rounded-r-none"
              style={{ minHeight: laid?.height ?? 480 }}
            >
              {laid && (view ? (
                <Graph laid={laid} role={role} steps={steps} picked={open} editable={editable} onPick={pick} onAdd={(r) => save(addCheckStep(steps, r))} onAddRole={(i, r) => save(addRole(steps, i, r))} />
              ) : (
                <Skeleton laid={laid} />
              ))}
            </div>
            {xl && view && (
              <div className="border-l border-line bg-ink-850 p-[18px] xl:rounded-r-xl">
                {panel || (p ? (
                  <div>
                    <div className="text-[16px] font-medium leading-tight">A change is waiting</div>
                    <p className="mt-1.5 text-[12.5px] text-fg-3">This is the flow the Lead proposes. Approve or reject it above, then tap anything to change the flow.</p>
                    <div className="mt-5">{plain}</div>
                  </div>
                ) : (
                  <div>
                    {plain}
                    <p className="mt-4 border-t border-line pt-3 text-[12px] text-fg-3">Tap anything on the flow to change it.</p>
                  </div>
                ))}
              </div>
            )}
          </div>
          {view && laid && !laid.note && laid.loop.length > 0 && <Legend />}
          {fail && !open && <FailLine why={fail} />}
          {!xl && plain && <div className="max-w-[560px]">{plain}</div>}
          {!starting && describe}
          {view && <Changes view={view} name={name} />}
          {ask && (
            <ConfirmDialog
              title={`Use the ${ask.name} template?`}
              body={`It replaces the flow you changed. You can undo it right after.`}
              confirmLabel={`Use ${ask.name}`}
              onConfirm={() => use(ask)}
              onClose={() => setAsk(null)}
            />
          )}
          {!xl && panel && (
            <Dialog title={open.role ? role(open.role).label : "Check"} size="sheet" onClose={() => close()} className="px-[18px] pb-[max(26px,env(safe-area-inset-bottom))] pt-2">
              <div aria-hidden className="mx-auto mb-3 h-1 w-[38px] rounded-full bg-ink-600" />
              {panel}
            </Dialog>
          )}
          </>
          )}
          <p aria-live="polite" className="sr-only">{said}</p>
        </>
      )}
    </SettingsCard>
  );
}

/** "In plain words" (#1049): the flow drawn, one numbered item per step in order, read only. A step that's off (the
 *  Design step, no Code Review) stays, dimmed with an Off chip and no number. A role nobody on the team has is its
 *  own line under its step. */
function PlainWords({ steps }: { steps: PlainStep[] }) {
  return (
    <div data-plain>
      <div className="eyebrow">In plain words</div>
      <ol className="mt-3 space-y-3.5">
        {steps.map((s, i) => (
          <li key={i} className="relative flex gap-3">
            {i < steps.length - 1 && <span aria-hidden className="absolute -bottom-3.5 left-[9.5px] top-5 w-px bg-line-strong" />}
            <span aria-hidden className={cx("flex size-5 shrink-0 items-center justify-center rounded-full border border-line-strong font-mono text-[11px] text-fg-2", !s.on && "border-dashed")}>{s.on ? s.n : ""}</span>
            <div className="min-w-0">
              <div className={cx("flex items-center gap-2 text-[13.5px] font-medium leading-5", s.on ? "text-fg" : "text-fg-3")}>
                {s.name}
                {!s.on && <span className="chip py-0">Off</span>}
              </div>
              <p className={cx("mt-0.5 text-[12.5px] leading-[1.45]", s.on ? "text-fg-2" : "text-fg-3")}>
                {s.text.map((t, j) => (typeof t === "string" ? t : <span key={j} className="chip py-0">{t.label}</span>))}
              </p>
              {s.skipped.map((x) => (
                <p key={x} className="mt-1 flex items-baseline gap-2 text-[12.5px] leading-[1.45] text-fg-2">
                  <span aria-hidden className="size-1.5 shrink-0 -translate-y-px rounded-full bg-warn" />
                  {x}
                </p>
              ))}
            </div>
          </li>
        ))}
      </ol>
    </div>
  );
}

/** The fail loop's words under the canvas, when the canvas is too narrow for them beside it. */
function Legend({ loops = 0, toYou = false }: { loops?: number; toYou?: boolean }) {
  return (
    <p className="flex items-center gap-2 text-[12px] text-fg-2">
      <span aria-hidden className="w-[18px] shrink-0 border-t-2 border-dashed border-bad" />
      <span>{toYou ? TO_YOU : loops ? <><span className="text-bad">Sent back {loops}×</span> {SENT}</> : <><span className="text-bad">Didn't pass?</span> {FAILS}</>}</span>
    </p>
  );
}

/** Live (#1034): the same graph, each node saying what its agent does on the picked ticket, with a running clock (with
 *  every ticket, which tickets it's on), beside the list of tickets in Delivery or the picked ticket's thread. Tapping
 *  a line of the thread shows the flow at that moment, its node lit. On a phone it opens on the list; a ticket shows
 *  its graph and its thread under it. */
function Live({ project, steps, role, xl, phone }: { project: string; steps: FlowStep[]; role: (r: string) => FlowRole; xl: boolean; phone: boolean }) {
  const { tickets, err, load } = useFlowLive(project);
  const [selN, setSel] = useState<number | null>(null);
  const [at, setAt] = useState<number | null>(null);
  const canvas = useWidth<HTMLDivElement>();
  const sel = (tickets && [...tickets.moving, ...tickets.finished].find((t) => t.number === selN)) || null;
  const roleOf = roleOfAgent(role);
  const pick = (n: number | null) => (setSel(n), setAt(null));
  const states = sel && nodeStates(sel, roleOf, at, steps.filter((s) => s.kind === "check").flatMap((s) => s.roles.map((r) => r.role)));
  const chips = !sel && tickets ? chipsByRole(tickets.moving, roleOf) : null;
  const lit = sel && at !== null ? sel.log[at]?.by : null;
  const live = (kind: StepKind, r: string): NodeLive | undefined => {
    // The Designer's sketch before the build isn't a round of the ticket's.
    if (kind === "design") return undefined;
    if (chips) return chips.has(r) ? { chips: chips.get(r) } : undefined;
    return { state: states?.get(r), lit: lit === r };
  };
  const loops = sel ? sel.log.slice(0, (at ?? sel.log.length - 1) + 1).filter((e) => e.what === "changes").length : 0;
  const toYou = !!sel && sentToYou(sel) && (at === null || at === sel.log.length - 1);
  // Below xl the thread sits under the graph: a tapped line brings its node (or the graph) into view when it's off
  // screen.
  const box = useRef<HTMLDivElement>(null);
  const show = (a: number | null) => {
    setAt(a);
    if (xl) return;
    requestAnimationFrame(() => {
      const lit = box.current?.querySelector("[data-lit]");
      const to = lit ?? box.current;
      const r = to?.getBoundingClientRect();
      if (!to || !r || (r.top >= 0 && r.bottom <= window.innerHeight)) return;
      const smooth = !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      to.scrollIntoView?.({ behavior: smooth ? "smooth" : "auto", block: lit ? "center" : "start" });
    });
  };
  const laid = canvas.width ? layout(graphRows(steps), canvas.width) : null;
  const graph = !phone || !!sel;
  const pane = <LivePane tickets={tickets} err={err} onRetry={load} sel={sel} onSel={pick} at={at} onAt={show} role={role} phone={phone} />;
  return (
    <>
      {phone && sel && (
        <button type="button" className="btn-ghost -ml-2.5 inline-flex items-center gap-1.5" onClick={() => pick(null)}>
          <ArrowLeft className="size-3.5" aria-hidden />
          All tickets
        </button>
      )}
      {graph && (
        <div ref={box} className="border-line max-sm:-mx-5 max-sm:border-y sm:rounded-xl sm:border xl:grid xl:grid-cols-[minmax(0,1fr)_320px]">
          {/* At least the graph's height: beside a taller pane the dotted canvas fills the column. */}
          <div ref={canvas.ref} className="relative bg-ink-900 bg-[radial-gradient(rgba(255,255,255,.08)_1px,transparent_1.3px)] bg-[length:22px_22px] sm:rounded-xl xl:rounded-r-none" style={{ minHeight: laid?.height ?? 480 }}>
            {laid && <Graph laid={laid} role={role} steps={steps} picked={null} editable={false} onPick={() => {}} onAdd={() => {}} onAddRole={() => {}} live={live} loops={loops} toYou={toYou} />}
          </div>
          {xl && <div className="border-l border-line bg-ink-850 p-[18px] xl:rounded-r-xl">{pane}</div>}
        </div>
      )}
      {graph && laid && !laid.note && laid.loop.length > 0 && <Legend loops={loops} toYou={toYou} />}
      {!xl && pane}
    </>
  );
}

function FailLine({ why }: { why: string }) {
  return <p role="alert" className="text-[12.5px] text-bad [overflow-wrap:anywhere]">Couldn't save: {why}. Your change was undone.</p>;
}

const place = (b: Box, o = { x: 0, y: 0 }) => ({ left: b.x - b.w / 2 - o.x, top: b.y - b.h / 2 - o.y, width: b.w, height: b.h });
const PILL = "absolute flex items-center justify-center rounded-full border border-line-strong bg-ink-900 text-[12px] text-fg-2";
const ADD = "hit-44 whitespace-nowrap rounded-full border border-dashed border-line-strong bg-ink-900 px-[9px] py-px text-[11.5px] text-fg-2 hover:text-fg";

/** The loading canvas: skeleton blocks where the default flow's nodes go, and its frame. No edges. */
function Skeleton({ laid }: { laid: Layout }) {
  return (
    <div aria-hidden>
      {[laid.start, laid.end].map((b, i) => <div key={i} className="skeleton absolute rounded-full" style={place(b)} />)}
      {laid.rows.map((r, i) =>
        r.frame ? (
          <div key={i}>
            <div className="absolute rounded-2xl border border-dashed border-line-strong" style={{ left: r.frame[0], top: r.frame[1], width: r.frame[2] - r.frame[0], height: r.frame[3] - r.frame[1] }} />
            {r.nodes.map((n, j) => <div key={j} className="skeleton absolute rounded-xl" style={place(n)} />)}
          </div>
        ) : (
          <div key={i} className="skeleton absolute rounded-xl" style={place(r.nodes[0])} />
        ),
      )}
    </div>
  );
}

/** The graph over the canvas: the edges and the loop (decoration), and the flow as an ordered list, one item per
 *  step, a frame's roles a list inside it, in reading and Tab order. */
function Graph({ laid, role, steps, picked, editable, onPick, onAdd, onAddRole, live, loops = 0, toYou = false }: {
  laid: Layout;
  /** In Live, what each node says. */
  live?: (kind: StepKind, role: string) => NodeLive | undefined;
  /** In Live, how many times the picked ticket was sent back: the loop's caption says so. */
  loops?: number;
  /** In Live, the picked ticket's last round went to the user: the caption says so. */
  toYou?: boolean;
  role: (r: string) => FlowRole;
  steps: FlowStep[];
  picked: Picked | null;
  editable: boolean;
  onPick: (p: Picked, checks?: boolean) => void;
  onAdd: (role: string) => void;
  onAddRole: (step: number, role: string) => void;
}) {
  const checks = laid.rows.filter((r) => r.kind === "check" && r.n >= 0).length;
  return (
    <>
      <svg aria-hidden focusable="false" className="pointer-events-none absolute inset-0 size-full overflow-visible">
        <defs>
          <marker id="loftflow-n" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6.5" markerHeight="6.5" orient="auto"><path d="M0 1L10 5L0 9z" className="fill-fg-3" /></marker>
          <marker id="loftflow-r" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6.5" markerHeight="6.5" orient="auto"><path d="M0 1L10 5L0 9z" className="fill-bad" /></marker>
        </defs>
        {laid.edges.map((e, i) => <path key={i} d={e.d} fill="none" strokeWidth={1.6} className="stroke-fg-3/70" markerEnd={e.arrow ? "url(#loftflow-n)" : undefined} />)}
        {laid.loop.map((d, i) => <path key={i} d={d} data-loop fill="none" strokeWidth={1.6} strokeDasharray="5 4" className="stroke-bad opacity-70" markerEnd={i === 0 ? "url(#loftflow-r)" : undefined} />)}
      </svg>
      <span className={PILL} style={place(laid.start)}>Ticket ready</span>
      <ol aria-label="LoftFlow">
        {laid.rows.map((r, i) => {
          const node = (n: LaidNode, o?: { x: number; y: number }) => {
            const q = { kind: r.kind, n: r.n, role: n.role };
            return <Node key={n.role} node={n} row={r} role={role(n.role)} origin={o} picked={!!picked && pickKey(picked) === pickKey(q)} onPick={editable ? (checks) => onPick(q, checks) : undefined} live={r.on ? live?.(r.kind, n.role) : undefined} />;
          };
          if (!r.frame) return <li key={i} data-kind={r.kind}>{node(r.nodes[0])}</li>;
          const [x1, y1, x2, y2] = r.frame;
          const step = stepOf(steps, { kind: "check", n: r.n, role: null });
          const caption = r.roles.length > 1 ? "Check · all at once" : "Check";
          const mark = r.mark && MARK[r.mark];
          const q = { kind: "check" as const, n: r.n, role: null };
          return (
            <li key={i} data-kind={r.kind} className={cx("absolute rounded-2xl border border-dashed bg-white/[0.018]", mark ? mark.border : "border-line-strong", r.mark === "removed" && "opacity-55")} style={{ left: x1, top: y1, width: x2 - x1, height: y2 - y1 }}>
              {editable ? (
                <button type="button" data-pick={pickKey(q)} aria-expanded={!!picked && pickKey(picked) === pickKey(q)} aria-label={`Check step ${r.n + 1} of ${checks}. Change.`} onClick={() => onPick(q)} className="hit-44 absolute left-3.5 top-0 -translate-y-1/2 whitespace-nowrap bg-ink-900 px-[7px] font-mono text-[10.5px] text-fg focus-visible:outline-2 focus-visible:outline-accent">
                  {caption}
                </button>
              ) : (
                <span className="absolute left-3.5 top-0 flex -translate-y-1/2 items-center gap-1.5 whitespace-nowrap bg-ink-900 px-[7px] font-mono text-[10.5px] text-fg-3">
                  {caption}
                  {mark && <span className={cx("rounded-full border bg-ink-950 px-1.5 text-[10px]", mark.text)}>{mark.word}</span>}
                </span>
              )}
              <ul aria-label={mark ? `${caption}, ${mark.word.toLowerCase()}` : caption}>{r.nodes.map((n) => <li key={n.role}>{node(n, { x: x1, y: y1 })}</li>)}</ul>
              {editable && step >= 0 && missingRoles(steps[step]).length > 0 && (
                <span className="absolute bottom-0 right-3.5 translate-y-1/2 has-[[aria-expanded=true]]:z-30">
                  <RoleMenuButton roles={missingRoles(steps[step]).map(role)} onPick={(x) => onAddRole(step, x)} label="+ Add a check" className={ADD} />
                </span>
              )}
            </li>
          );
        })}
      </ol>
      <span className={PILL} style={place(laid.end)}>Ready to merge</span>
      {laid.add && (
        <span data-add-step className="absolute -translate-x-1/2 -translate-y-1/2 has-[[aria-expanded=true]]:z-30" style={{ left: laid.add.x, top: laid.add.y }}>
          <RoleMenuButton roles={missingRoles(null).map(role)} onPick={onAdd} label="+ Add a check step" className={ADD} />
        </span>
      )}
      {laid.note && (
        <p className="absolute w-40 text-[12.5px] leading-[1.4] text-fg-2" style={{ left: laid.note.x, top: laid.note.y }}>
          {toYou ? TO_YOU : loops ? <><span className="font-medium text-bad">Sent back {loops}×</span> {SENT}</> : <><span className="font-medium text-bad">Didn't pass?</span> {FAILS}</>}
        </p>
      )}
    </>
  );
}

/** One role's node: its sticker, its name and what it does, a proposal's mark, and the label pill on the edge into it.
 *  A button opening its panel when the flow is editable. A ghost (an optional step that's off) shows its switch off. */
function Node({ node, row, role, origin = { x: 0, y: 0 }, picked, onPick, live }: {
  node: LaidNode;
  row: LaidRow;
  role: FlowRole;
  origin?: { x: number; y: number };
  picked: boolean;
  onPick?: (checks?: boolean) => void;
  live?: NodeLive;
}) {
  const ghost = !row.on;
  const nobody = !role.agent;
  const mark = node.mark && MARK[node.mark];
  const words = node.label ? labelWords(node.label) : "";
  // In a wrapped frame no edge reaches the node, so its label is its line.
  const asLine = !!row.wrapped && !!words;
  // Skipped never rests on the dimmed look alone: its words show even in a node too narrow for other lines.
  const skipped = !asLine && !ghost && nobody;
  const line = asLine ? words : ghost ? (row.kind === "design" ? "Off · no mockups" : "Off · final read") : skipped ? (node.stacked ? "Skipped" : "No agent · skipped") : lineOf(row.kind, node.role);
  const size = node.stacked ? 28 : ghost ? 26 : 32;
  const tone = live?.chips ? "run" : live?.state?.tone;
  const liveLine = live?.chips ? (
    <span className="flex flex-wrap gap-1">{live.chips.map((n) => <span key={n} className="rounded-full bg-accent px-1.5 font-mono text-[10.5px] font-medium text-ink-950">#{n}</span>)}</span>
  ) : live?.state && <StateLine role={node.role} state={live.state} short={node.stacked} />;
  const look = cx(
    "absolute flex items-center rounded-xl border-[1.5px] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent",
    // A stacked node keeps its padding small: at 320 "Reviews the screens" needs all but 2px of it.
    node.stacked ? "flex-col justify-center gap-0.5 px-0.5 py-1.5 text-center" : "gap-[9px] px-2.5 text-left",
    ghost ? "border-dashed bg-ink-900" : "bg-ink-800",
    picked ? "border-accent ring-4 ring-accent/15" : mark ? mark.border : tone ? TONE[tone] : "border-line-strong",
    live?.lit && "ring-4 ring-accent/15",
    (ghost || nobody || node.mark === "removed" || tone === "skip") && "opacity-55",
  );
  const body = (
    <>
      {role.agent ? <Sticker avatar={role.agent.avatar} size={size} /> : <span className="shrink-0 rounded-full border border-dashed border-fg-3/60" style={{ width: size, height: size }} />}
      <span className={cx("min-w-0", node.stacked ? "w-full" : "flex-1")}>
        <b className={cx("block font-medium leading-tight text-fg", node.stacked ? "text-[12.5px]" : "text-[13.5px]", node.bare ? "line-clamp-2 [overflow-wrap:break-word]" : "truncate", node.mark === "removed" && "line-through decoration-fg-3")}>{role.label}</b>
        {liveLine && !skipped ? <span className={cx("block truncate leading-snug", node.stacked ? "text-[10.5px]" : "text-[11.5px]")}>{liveLine}</span>
        : (asLine || skipped || !node.bare) && line && <span className={cx("block leading-snug", asLine ? "line-clamp-2 font-mono text-fg-2" : "truncate text-fg-3", node.stacked ? "text-[10.5px]" : "text-[11.5px]")}>{line}</span>}
      </span>
      {ghost && <span aria-hidden className="relative h-[18px] w-[30px] shrink-0 rounded-full bg-ink-600 after:absolute after:left-0.5 after:top-0.5 after:size-3.5 after:rounded-full after:bg-fg-2 after:content-['']" />}
      {mark && <span className={cx("absolute right-2 top-0 -translate-y-1/2 rounded-full border bg-ink-950 px-1.5 font-mono text-[10px] leading-4", mark.text)}>{mark.word}</span>}
    </>
  );
  const now = live?.chips ? `on ${live.chips.map((n) => `#${n}`).join(", ")}` : live?.state && eventWords(node.role, live.state.what).toLowerCase();
  const label = [role.label, ghost ? "off" : nobody ? "no one on the team, skipped" : role.agent?.name, asLine && words, mark?.word.toLowerCase(), now].filter(Boolean).join(", ");
  const at = node.tag && { left: node.tag.x - origin.x, top: node.tag.y - node.tag.h / 2 - origin.y };
  const TAG = "absolute -translate-x-1/2 whitespace-nowrap rounded-full border bg-ink-900 px-[7px] font-mono text-[10.5px] leading-4";
  const tag = at && (
    onPick && row.kind === "check" ? (
      <button type="button" aria-label={`${role.label} checks ${words}. Change.`} title={words} onClick={() => onPick(true)} className={cx(TAG, "hit-44 border-line-strong text-fg focus-visible:outline-2 focus-visible:outline-accent")} style={at}>
        {words}
      </button>
    ) : (
      <span title={words} className={cx(TAG, node.mark === "changed" ? "border-warn/45 text-fg" : "border-line-strong text-fg-2")} style={at}>{words}</span>
    )
  );
  return (
    <>
      {tag}
      {onPick ? (
        <button type="button" data-pick={pickKey({ kind: row.kind, n: row.n, role: node.role })} aria-haspopup="dialog" aria-expanded={picked} aria-label={label} onClick={() => onPick()} className={cx(look, "scroll-mt-24 transition-colors hover:bg-ink-700")} style={place(node, origin)}>
          {body}
        </button>
      ) : (
        <div role="group" aria-label={label} data-lit={live?.lit || undefined} className={look} style={place(node, origin)}>{body}</div>
      )}
    </>
  );
}

/** What a node says in Live: the tickets its agent is on now (every ticket), or what it did on the picked one. `lit`:
 *  the thread's picked line is its. */
type NodeLive = { chips?: number[]; state?: NodeState; lit?: boolean };
const TONE: Record<Tone, string> = { run: "border-accent", ok: "border-good", fail: "border-bad", skip: "border-line-strong" };

/** A node's live line: "Working · 2m 14s" with its clock, "Passed · 4m", "Asked for changes"; on a narrow node, shorter. */
function StateLine({ role, state, short }: { role: string; state: NodeState; short: boolean }) {
  if (state.tone === "run") {
    return <span className="text-accent">{!short && "Working · "}<RunTimer startedAt={state.since} /></span>;
  }
  if (state.tone === "skip") return <span className="text-fg-3">Skipped</span>;
  const words = short ? (state.tone === "fail" ? "Changes" : role === "dev" ? "Built" : "Passed") : eventWords(role, state.what);
  // A changes verdict's words fill the line: no time after them.
  const t = !short && state.tone !== "fail" && tookText(state.took);
  return <span className={state.tone === "fail" ? "text-bad" : "text-good"}>{words}{t && ` · ${t}`}</span>;
}

/** A node's or a frame's panel: what the step does and its edits, by what was tapped. Beside the canvas at xl, in the
 *  sheet below. */
function Panel({ steps, picked, role, project, fail, focusChecks, save, onMove, onClose }: {
  steps: FlowStep[];
  picked: Picked;
  role: (r: string) => FlowRole;
  project: string;
  fail: string | null;
  focusChecks: boolean;
  save: (next: FlowStep[]) => void;
  onMove: (n: number) => void;
  onClose: (to?: string) => void;
}) {
  const i = stepOf(steps, picked);
  const s: FlowStep | undefined = steps[i];
  const r = picked.role ? role(picked.role) : null;
  const heading = useRef<HTMLHeadingElement>(null);
  const checksBox = useRef<HTMLDivElement>(null);
  const box = useRef<HTMLElement>(null);
  const key = pickKey(picked);
  useEffect(() => {
    (focusChecks ? checksBox.current?.querySelector<HTMLElement>("input:checked") : heading.current)?.focus();
    // In the sheet, the tapped node shows above it.
    document.querySelector(`[data-pick="${key}"]`)?.scrollIntoView?.({ block: "start" });
  }, [key, focusChecks]);
  // Esc closes the side panel; the sheet's dialog has its own.
  useEffect(() => {
    const el = box.current;
    const esc = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    el?.addEventListener("keydown", esc);
    return () => el?.removeEventListener("keydown", esc);
  }, [onClose]);

  const checks = steps.filter((x) => x.kind === "check").length;
  const others = s?.roles.filter((x) => x.role !== picked.role).map((x) => role(x.role).label) ?? [];
  const sub =
    picked.kind === "check" ? (r ? `Check step${others.length ? `, with ${listed(others)}` : ""}` : `Check step ${picked.n + 1} of ${checks}`)
    : { design: "Design step", build: "Build step", final_review: "Final review step" }[picked.kind];
  const title = r?.label ?? (s && s.roles.length > 1 ? "Check · all at once" : "Check");
  const here = s?.roles.find((x) => x.role === picked.role);

  const row = (label: string, body: ReactNode) => (
    <div className="mt-4">
      <div className="eyebrow mb-[5px]">{label}</div>
      <div className="text-[13.5px] text-fg-2">{body}</div>
    </div>
  );
  // The Designer's panel says where it works in this flow, the tapped node's job lit.
  const jobs = r?.role === "designer" ? designerJobs(steps) : [];
  const does = (text?: string) =>
    jobs.length ? row("In this flow", (
      <ul className="space-y-1.5">
        {jobs.map((j) => {
          const lit = j.kind === picked.kind;
          return (
            <li key={j.kind} className="flex items-baseline gap-2">
              <span aria-hidden className={cx("size-[7px] shrink-0 rounded-full", lit ? "bg-accent" : "border border-fg-3")} />
              <span>{j.text} <span className={lit ? "text-fg" : undefined}>{j.does}</span></span>
            </li>
          );
        })}
      </ul>
    )) : text && row("Does", text);
  const fails = row("If it doesn't pass", <span className="flex items-baseline gap-2"><span className="size-[7px] shrink-0 rounded-full bg-bad" />{FAILS}</span>);
  // Focus goes to the step's caption, or to "+ Add a check step" when the whole step went.
  const remove = (text: string, next: FlowStep[], to: string) => (
    <button type="button" className="mt-[18px] w-full border-t border-line pt-3 text-left text-[13px] text-bad hover:underline" onClick={() => (save(next), onClose(to))}>{text}</button>
  );
  const toggle = (label: string, on: boolean, text: string, next: FlowStep[]) => (
    <span className="flex items-center gap-2.5">
      <button type="button" role="switch" aria-checked={on} aria-label={label} onClick={() => save(next)} className={cx("hit-44 flex h-5 w-9 shrink-0 items-center rounded-full p-0.5 transition-colors", on ? "bg-accent" : "bg-ink-700")}>
        <span className={cx("size-4 rounded-full bg-ink-950 transition-transform", on && "translate-x-4")} />
      </button>
      {text}
    </span>
  );

  return (
    <section ref={box} aria-label={title} className="motion-safe:animate-rise">
      {fail && <div className="mb-3"><FailLine why={fail} /></div>}
      <div className="flex items-center gap-3">
        {r && (r.agent ? <Sticker avatar={r.agent.avatar} size={40} /> : <span className="size-10 shrink-0 rounded-full border border-dashed border-fg-3/60" />)}
        <div className="min-w-0">
          <h2 ref={heading} tabIndex={-1} className="truncate text-[16px] font-medium leading-tight outline-none">{title}</h2>
          <div className="text-[12.5px] text-fg-3">{sub}</div>
        </div>
        <button type="button" aria-label="Close" onClick={() => onClose()} className="hit-44 -mr-1 ml-auto self-start rounded-full p-1 text-fg-3 hover:text-fg"><X className="size-4" /></button>
      </div>

      {picked.kind === "build" && (
        <>
          {row("Does", DOES.dev)}
          {row("When a check fails", "The ticket comes back here. The Dev fixes it and every check runs again.")}
          <p className="mt-4 text-[12px] text-fg-3">Always in the flow.</p>
        </>
      )}

      {picked.kind === "design" && (
        <>
          {does("Draws the mockups before anything is built.")}
          {row("Design step", toggle("Design step", !!s?.on, "Draw the mockups for UI tickets before the Dev builds them.", setDesign(steps, !s?.on)))}
        </>
      )}

      {picked.kind === "final_review" && (
        <>
          {row("Does", DOES.code_reviewer)}
          {s && fails}
          {row("Final review", toggle("Final review", !!s, "Read every change once every check has passed.", s ? removeStep(steps, i) : addFinalReview(steps)))}
        </>
      )}

      {picked.kind === "check" && s && r && (
        <>
          {does(DOES[r.role])}
          <div ref={checksBox}>
            <Checks project={project} role={r} label={here?.label} onPick={(l) => save(setLabel(steps, i, r.role, l))} />
          </div>
          {fails}
          {remove("Remove from Check", removeRole(steps, i, r.role), `[data-pick="${pickKey({ kind: "check", n: picked.n, role: null })}"]`)}
        </>
      )}

      {picked.kind === "check" && s && !r && (
        <>
          {row("Agents", (
            <span className="flex flex-wrap items-center gap-2">
              {s.roles.map((x) => <RoleChip key={x.role} role={role(x.role)} label={x.label} />)}
              <RoleMenuButton roles={missingRoles(s).map(role)} onPick={(x) => save(addRole(steps, i, x))} label="+ Add a check" className="hit-44 rounded-full border border-dashed border-line-strong px-2.5 py-0.5 text-[12.5px] text-fg-2 hover:text-fg" />
            </span>
          ))}
          {checks > 1 && (
            <div className="mt-4 flex flex-wrap gap-2">
              {([["Move earlier", -1], ["Move later", 1]] as const).map(([text, by]) => (
                <button key={text} type="button" className="btn" disabled={by < 0 ? picked.n === 0 : picked.n === checks - 1} onClick={() => (save(moveStep(steps, i, i + by)), onMove(picked.n + by))}>{text}</button>
              ))}
            </div>
          )}
          {remove("Remove this step", removeStep(steps, i), "[data-add-step] button")}
        </>
      )}
    </section>
  );
}

/** Which tickets a role checks: every ticket, or only those with one of the repo's labels. One tap saves. */
function Checks({ project, role, label, onPick }: { project: string; role: FlowRole; label?: string; onPick: (l: string | null) => void }) {
  const [labels, setLabels] = useState<{ list: string[] } | { err: string } | null>(null);
  useEffect(() => {
    api.projectLabels(project).then((v) => setLabels({ list: v.labels })).catch((e) => setLabels({ err: errorText(e) }));
  }, [project]);
  const list = labels && "list" in labels ? (label && !labels.list.includes(label) ? [label, ...labels.list] : labels.list) : label ? [label] : [];
  const radio = (on: boolean, text: ReactNode, l: string | null) => (
    <label key={l ?? ""} className="flex cursor-pointer items-center gap-2 py-1 text-[13.5px] text-fg-2">
      <input type="radio" name={`checks-${role.role}`} checked={on} onChange={() => onPick(l)} className="peer sr-only" />
      <span aria-hidden className={cx("size-3.5 shrink-0 rounded-full peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent", on ? "border-4 border-accent" : "border-[1.5px] border-fg-3")} />
      {text}
    </label>
  );
  return (
    <div className="mt-4" role="radiogroup" aria-label={`${role.label} checks`}>
      <div className="eyebrow mb-[5px]">Checks</div>
      {radio(!label, "Every ticket", null)}
      <div className="pt-1 text-[13.5px] text-fg-2">Only tickets labelled</div>
      <div className="max-h-60 overflow-y-auto pl-1">
        {list.map((l) => radio(l === label, <span className="rounded-full border border-line-strong px-[7px] font-mono text-[11px] text-fg">{l}</span>, l))}
        {labels === null && <div className="my-1.5 h-5 w-32 skeleton rounded-lg" />}
        {labels && "err" in labels && <p className="py-1.5 text-[12px] text-bad [overflow-wrap:anywhere]">Couldn't read the repo's labels: {labels.err}</p>}
      </div>
    </div>
  );
}

/** A Lead's proposal waiting for this project, above its marked graph: its reason, Approve or Reject (as in Needs you). */
function ProposalBanner({ item, onDone }: { item: NeedsYouItem; onDone: () => void }) {
  const p = item.loftflow!;
  const act = useAction();
  const [doing, setDoing] = useState<keyof typeof DONE | null>(null);
  const send = (d: keyof typeof DONE) => {
    setDoing(d);
    act.run(async () => {
      await api.decideLoftflow(p.id, d);
      toast(DONE[d]);
      onDone();
    });
  };
  const button = (d: keyof typeof DONE, label: string, primary: boolean) => (
    <button type="button" className={cx(primary ? "btn-primary" : "btn", act.busy && doing === d && "animate-breathe disabled:opacity-100")} disabled={act.busy} aria-busy={act.busy && doing === d} onClick={() => send(d)}>
      {label}
    </button>
  );
  return (
    <div className="space-y-3 rounded-2xl border border-info/40 bg-ink-850 p-4" data-loftflow-proposal>
      <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
        {p.lead_avatar && <Sticker avatar={p.lead_avatar} lead size={24} />}
        <span className="text-[14px] text-fg">{item.agent?.name ?? "Lead"}</span>
        <span className="chip border-warn/40 text-warn">LoftFlow change</span>
      </div>
      <h3 className="text-[15px] font-medium [overflow-wrap:anywhere]">{item.title}</h3>
      {(item.text || item.reason) && <blockquote className="border-l-2 border-line-strong pl-3 text-[13.5px] text-fg-2 [overflow-wrap:anywhere]">{item.text || item.reason}</blockquote>}
      {p.stale && <p className="text-[13px] text-warn">You changed the LoftFlow after the Lead proposed this. Approving replaces your change with the Proposed flow.</p>}
      <div className="flex flex-wrap items-center gap-2">
        {button("approve", "Approve", true)}
        {button("reject", "Reject", false)}
      </div>
      <ErrorLine error={act.error} />
    </div>
  );
}

/** A role, read-only: its agent's sticker, its name and its label. */
export function RoleChip({ role, label }: { role: FlowRole; label?: string }) {
  return (
    <span className="inline-flex max-w-full min-w-0 items-center gap-1.5 whitespace-nowrap rounded-full border border-line-strong bg-ink-850 py-0.5 pl-1 pr-3 text-[13px]" title={role.agent?.name}>
      {role.agent ? <Sticker avatar={role.agent.avatar} size={20} /> : <span className="size-5 shrink-0 rounded-full border border-dashed border-fg-3/60" />}
      <span className="shrink-0 text-[13px] text-fg">{role.label}</span>
      {label && <span className="chip block min-w-0 truncate py-0 text-[10.5px]" title={label}>{label}</span>}
    </span>
  );
}

/** A button that opens the menu of roles to add: each with its agent, or dimmed when the team has no one in it. */
function RoleMenuButton({ roles, onPick, label, className }: { roles: FlowRole[]; onPick: (role: string) => void; label: ReactNode; className: string }) {
  const [open, setOpen] = useState(false);
  if (roles.length === 0) return null;
  return (
    <Popover open={open} onClose={() => setOpen(false)} menu={
      <div role="menu" aria-label="Add a role" className="p-1">
        {roles.map((r) => (
          <button key={r.role} type="button" role="menuitem" onClick={() => (setOpen(false), onPick(r.role))} className="flex w-full items-center gap-3 rounded-lg px-2.5 py-2 text-left hover:bg-white/5 focus-visible:bg-white/5 focus-visible:outline-none">
            {r.agent ? <Sticker avatar={r.agent.avatar} size={28} /> : <span className="size-7 shrink-0 rounded-full border border-dashed border-fg-3/60" />}
            <span className={cx("min-w-0", !r.agent && "opacity-60")}>
              <span className="block text-[13.5px] text-fg">{r.label}</span>
              <span className="block text-[11.5px] text-fg-3">{r.agent ? r.agent.name : "No one on the team: the step skips it"}</span>
            </span>
          </button>
        ))}
      </div>
    }>
      <button type="button" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)} className={className}>
        {label}
      </button>
    </Popover>
  );
}

/** A menu under its button, closed by a click outside or Escape. */
function Popover({ open, onClose, menu, children }: { open: boolean; onClose: () => void; menu: ReactNode; children: ReactNode }) {
  const box = useRef<HTMLSpanElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  // Opened near a phone's right edge, the menu moves left to stay on screen.
  const [shift, setShift] = useState(0);
  useLayoutEffect(() => {
    if (!open || !pop.current || !box.current) return setShift(0);
    setShift(menuShift(box.current.getBoundingClientRect().left, pop.current.offsetWidth, document.documentElement.clientWidth));
  }, [open]);
  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => !box.current?.contains(e.target as Node) && onClose();
    const esc = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    document.addEventListener("mousedown", close);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("mousedown", close);
      document.removeEventListener("keydown", esc);
    };
  }, [open, onClose]);
  return (
    <span ref={box} className="relative inline-flex">
      {children}
      {open && (
        <div ref={pop} style={{ left: shift }} className="absolute top-full z-30 mt-1.5 w-72 max-w-[calc(100vw-2rem)] rounded-xl border border-line-strong bg-ink-800 shadow-xl">
          {menu}
        </div>
      )}
    </span>
  );
}

/** The change log: who changed the LoftFlow and when, newest first, the last 5 with Show all for the rest. */
function Changes({ view, name }: { view: LoftFlowView; name: (r: string) => string }) {
  const [all, setAll] = useState(false);
  const lines = [...view.log.map((e) => ({ text: changeLine(e, name), at: e.at as string | null })), { text: "Made from the Ticket reviewers setting", at: null }];
  const shown = all ? lines : lines.slice(0, SHOWN_CHANGES);
  return (
    <div className="space-y-1">
      <div className="eyebrow pb-1">Changes</div>
      <ul className="divide-y divide-line border-t border-line">
        {shown.map((l, i) => (
          <li key={i} className="flex items-baseline gap-3 py-2 text-[13px] text-fg-2">
            <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{l.text}</span>
            {l.at && <span className="shrink-0 font-mono text-[11px] text-fg-3" title={fmtDateTime(l.at)}>{relTime(l.at)}</span>}
          </li>
        ))}
      </ul>
      {!all && lines.length > SHOWN_CHANGES && (
        <button type="button" className="btn-ghost -ml-2.5" onClick={() => setAll(true)}>Show all</button>
      )}
    </div>
  );
}
