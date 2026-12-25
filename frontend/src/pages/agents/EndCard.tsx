import { useCallback, useEffect, useState } from "react";
import { Link } from "react-router";
import { CircleDot, Eraser, ExternalLink, FileText, GitBranch, GitMerge, Palette, Play, Users } from "lucide-react";
import { cx } from "../../lib/format";
import { teamNote } from "../../lib/teamNote";
import { ActionButton } from "../../components/ActionButton";
import { ErrorLine } from "../../components/Callout";
import { startDeliveryLabel, startDeliveryTitle } from "../../lib/startDelivery";
import { endCardHeading, uiGrillHold, uiGrillStartedLabel, uiGrillState } from "../../lib/uiGrill";
import { useServerEvents, type ServerEvent } from "../../lib/events";
import { errorText, useAction } from "../../lib/useAction";
import { StartWarning } from "../../components/StartWarning";
import { DesignWait, designWaiting } from "../../components/DesignWait";
import { WorkflowWarnings } from "../../components/WorkflowWarnings";
import { api, type DesignWait as DesignWaitType, type WaitsOn, type DeliveryStarted, type EndCard as Card, type CardSpec, type PlannedIssue } from "../../lib/api";

/** A published spec or ticket: a GitHub issue, or (no repo) a Loft issue, which opens here and has no number. */
function Issue({ i, icon, inLoft }: { i: PlannedIssue; icon: React.ReactNode; inLoft: boolean }) {
  const cls = "group flex items-start gap-2.5 rounded-lg px-2 py-1.5 hover:bg-white/[0.04]";
  const inner = (
    <>
      {icon}
      <span className="min-w-0 flex-1 text-[13px]">
        {!inLoft && <span className="font-mono text-fg-3">#{i.number}</span>} {i.title || "Untitled"}
      </span>
      {!inLoft && <ExternalLink className="mt-0.5 size-3.5 shrink-0 text-fg-3 opacity-0 transition group-hover:opacity-100" />}
    </>
  );
  return inLoft ? <Link to={i.url} className={cls}>{inner}</Link> : <a href={i.url} target="_blank" rel="noopener noreferrer" className={cls}>{inner}</a>;
}

/** A spec's key on the card: two repos can each have a #1. */
const keyOf = (d: { repo: string; spec: number }) => `${d.repo}#${d.spec}`;

/** Who started this spec, read from the card the backend sends back. */
function startedOf(card: Card | undefined, d: { repo: string; spec: number }): DeliveryStarted | null {
  return [card, ...(card?.more ?? [])].find((c) => c?.delivery && keyOf(c.delivery) === keyOf(d))?.delivery?.started ?? null;
}

type Action = ReturnType<typeof useAction>;
type Run = (a: Action, f: () => Promise<unknown>) => Promise<unknown>;

/** One published spec (or standalone ticket) with its tickets, its own Start delivery and, with UI tickets and a
 *  Designer in the team, its UI grill. `entry` is its place on the card: 0 the top one, then `more`'s. */
function SpecBlock({ agentId, messageId, entry, item, busy, run, starting, merging, grilling, outcome, showRepo, note, extra }: { agentId: string; messageId: number; entry: number; item: CardSpec; busy: boolean; run: Run; starting: Action; merging: Action; grilling: Action; outcome?: DeliveryStarted | string; showRepo: boolean; note?: React.ReactNode; extra?: React.ReactNode }) {
  const [started, setStarted] = useState<DeliveryStarted | null>(null);
  const [grillStarted, setGrillStarted] = useState(false);
  const uiGrill = item.ui_grill;
  const grill = uiGrillState(uiGrill, grillStarted);
  // A plan kept in a folder with no git: Start delivery asks before setting it up.
  const [askGit, setAskGit] = useState<string | null>(null);
  const [declined, setDeclined] = useState(false);
  const delivery = item.delivery;
  // What the spec's tickets wait on in another spec, read while it hasn't started: Start delivery warns first. And
  // whether its UI grill is running: Start delivery waits for it.
  const [waits, setWaits] = useState<WaitsOn[]>([]);
  const [hold, setHold] = useState<ReturnType<typeof uiGrillHold>>(null);
  const [designWait, setDesignWait] = useState<DesignWaitType | null>(null);
  const [warn, setWarn] = useState(false);
  // Started somewhere else (the issue page, the Designer's card, another device): the summary says so, and the card
  // stops reading it.
  const [underWay, setUnderWay] = useState(false);
  const notStarted = !!delivery && !delivery.started && !started && !underWay;
  const reloadWaits = useCallback(() => {
    if (!delivery) return;
    api.deliverySummaries().then((all) => {
      const d = all.find((d) => d.repo === delivery.repo && d.spec === delivery.spec);
      setWaits(d?.waits_on ?? []);
      setHold(uiGrillHold(d));
      setDesignWait(d?.design_wait ?? null);
      if (d?.started) setUnderWay(true);
    }).catch(() => {});
  }, [delivery?.repo, delivery?.spec]);
  useEffect(() => {
    if (notStarted) reloadWaits();
  }, [reloadWaits, notStarted, grillStarted]);
  // A UI grill that starts or ends changes the Delivery: read it again.
  useServerEvents(useCallback((e: ServerEvent) => {
    if (notStarted && ((e.type === "delivery" && e.repo === delivery?.repo && e.spec === delivery?.spec) || e.type === "resync")) reloadWaits();
  }, [notStarted, delivery?.repo, delivery?.spec, reloadWaits]));
  const start = (initGit: boolean) =>
    run(starting, async () => {
      setWarn(false);
      if (!delivery) return;
      const r = await api.startDelivery(agentId, messageId, delivery.repo, delivery.spec, initGit);
      if (r.needs_git) return setAskGit(r.dir ?? "the project folder");
      setAskGit(null);
      setStarted(startedOf(r.message.meta?.grill?.end_card, delivery));
    });
  const startedOn = started ?? (typeof outcome === "object" ? outcome : null) ?? delivery?.started ?? null;
  // A plan kept in Loft ends with Merge, once its reviews passed.
  const [stage, setStage] = useState<{ state: string; branch: string; base: string } | null>(null);
  const [merged, setMerged] = useState<string | null>(null);
  useEffect(() => {
    if (!delivery?.local || !startedOn) return;
    let live = true;
    api.deliveryState(delivery.repo, delivery.spec).then((s) => live && setStage(s)).catch(() => {});
    return () => {
      live = false;
    };
  }, [delivery?.local, delivery?.repo, delivery?.spec, !!startedOn]);
  return (
    <div>
      {showRepo && <div className="mb-1 font-mono text-[10.5px] text-fg-3">{item.repo || "kept in Loft"}</div>}
      <div className="space-y-0.5">
        {item.spec && <Issue i={item.spec} inLoft={!item.repo} icon={<FileText className="mt-0.5 size-3.5 shrink-0 text-accent" />} />}
        {item.tickets.map((t) => <Issue key={t.url} i={t} inLoft={!item.repo} icon={<CircleDot className="mt-0.5 size-3.5 shrink-0 text-good" />} />)}
      </div>
      {askGit && (
        <div className="mt-3 space-y-2 rounded-xl border border-accent/25 bg-accent/[0.05] px-3 py-2 text-[12.5px] text-fg-2">
          <div>
            <span className="break-all font-mono text-[11.5px] text-fg">{askGit}</span> has no git yet. Set it up? Loft runs <span className="font-mono">git init</span>, adds a <span className="font-mono">.gitignore</span> for junk and secret files like <span className="font-mono">.env</span> and keys, and commits the folder as it is. Then the Delivery starts.
          </div>
          <div className="flex flex-wrap gap-2">
            <ActionButton className="text-[12px]" icon={<GitBranch className="size-3.5" />} pending={starting.busy} pendingLabel="Setting up git…" disabled={busy} onClick={() => start(true)}>
              Set up git and start
            </ActionButton>
            <button className="btn text-[12px]" disabled={busy} onClick={() => { setAskGit(null); setDeclined(true); }}>
              Not now
            </button>
          </div>
        </div>
      )}
      {declined && !askGit && !startedOn && <div className="mt-3 text-[12px] text-fg-3">Nothing was set up: the plan stays as Loft issues.</div>}
      {item.workflows && <WorkflowWarnings check={item.workflows} className="mt-3" />}
      {note}
      {delivery && !startedOn && designWait && <DesignWait wait={designWait} spec={item.repo ? delivery.spec : null} started={false} showButton={!uiGrill} className="mt-3" />}
      {warn && !startedOn && waits.length > 0 && <StartWarning waits={waits} onStart={() => start(false)} startPending={starting.busy} onCancel={() => setWarn(false)} onStarted={reloadWaits} />}
      <div className="mt-3 flex flex-wrap items-center gap-2">
        {delivery && !startedOn && !askGit && (
          <ActionButton
            className="text-[12.5px]"
            icon={<Play className="size-3.5" />}
            pending={starting.busy}
            pendingLabel={startDeliveryLabel(true)}
            disabled={busy || !!hold}
            title={hold?.title ?? startDeliveryTitle(delivery, item.tickets[0]?.title)}
            onClick={() => (waits.length ? setWarn(true) : start(false))}
          >
            {startDeliveryLabel(false)}
          </ActionButton>
        )}
        {delivery && !startedOn && hold && (
          <Link to={`/agents/${hold.agent_id}`} title={hold.title} className="font-mono text-[11.5px] text-accent hover:underline" data-ui-grill-hold>
            {hold.label}
          </Link>
        )}
        {delivery && startedOn && (
          <Link to={`/agents/${startedOn.agent_id}`} className="font-mono text-[11.5px] text-accent hover:underline">
            {startedOn.design?.length ? `Delivery started · ${designWaiting(startedOn.design, true)}` : startedOn.ticket === 0 ? `Delivery started · ${startedOn.agent_name} hands out the tickets` : `Delivery started · ${delivery.local ? `“${startedOn.title ?? ""}”` : `#${startedOn.ticket}`} with ${startedOn.agent_name}`}
          </Link>
        )}
        {delivery?.local && stage?.state === "ready" && !merged && (
          <ActionButton
            className="text-[12.5px]"
            icon={<GitMerge className="size-3.5" />}
            pending={merging.busy}
            pendingLabel="Merging…"
            disabled={busy}
            title={`Merges ${stage.branch} into ${stage.base} in the Dev's clone. Your copy of the project isn't touched.`}
            onClick={() => run(merging, async () => setMerged((await api.mergeDelivery(delivery.repo, delivery.spec)).message))}
          >
            Merge
          </ActionButton>
        )}
        {uiGrill && grill === "offer" && (
          <ActionButton
            variant="secondary"
            className="text-[12.5px]"
            icon={<Palette className="size-3.5" />}
            pending={grilling.busy}
            pendingLabel="Starting…"
            disabled={busy}
            title={`Starts ${uiGrill.agent_name}'s UI grill on this spec's screens: “${uiGrill.message}”`}
            onClick={() => run(grilling, async () => {
              await api.startUiGrill(agentId, messageId, entry);
              setGrillStarted(true);
            })}
          >
            UI grill
          </ActionButton>
        )}
        {/* While it runs, the line beside Start delivery links to the Designer's chat already. */}
        {uiGrill && grill === "started" && !(hold && delivery && !startedOn) && (
          <Link to={`/agents/${uiGrill.agent_id}`} className="font-mono text-[11.5px] text-accent hover:underline">
            {uiGrillStartedLabel(uiGrill)}
          </Link>
        )}
        {typeof outcome === "string" && !startedOn && <span className="text-[12px] text-bad">{outcome}</span>}
        {delivery?.local && (merged || stage?.state === "merged") && <span className="font-mono text-[11.5px] text-good">{merged ?? `Merged ${stage?.branch} into ${stage?.base}`}</span>}
        {extra}
      </div>
    </div>
  );
}

/** The end of a planning grill: the specs and tickets it published, each with Start delivery when it has a
 *  Delivery (otherwise Clear context leaves the next message in the composer), and the team check. The end of a
 *  UI grill (`kind: "ui"`): its spec and UI tickets, with the spec's Start delivery. */
export function EndCard({ agentId, messageId, card, onClear }: { agentId: string; messageId: number; card: Card; onClear: (next: string) => Promise<void> }) {
  const clear = useAction();
  const sendSetup = useAction();
  const starting = useAction();
  const merging = useAction();
  const grilling = useAction();
  const all = [clear, sendSetup, starting, merging, grilling];
  const busy = all.some((a) => a.busy);
  const [sent, setSent] = useState(false);
  // One error line for the card: the last action's.
  const run: Run = (a, f) => {
    for (const x of all) x.setError(null);
    return a.run(f);
  };
  const setup = card.setup;
  const shown = sent || !!setup?.sent_at;
  const items: CardSpec[] = [card, ...(card.more ?? [])];
  // Start every spec: one after the other, each on its own Lead; a spec that can't start says why, the rest go on.
  const [outcome, setOutcome] = useState<Record<string, DeliveryStarted | string>>({});
  const todo = items.filter((i) => i.delivery && !i.delivery.started && typeof outcome[keyOf(i.delivery)] !== "object");
  const startAll = () =>
    run(starting, async () => {
      for (const { delivery } of todo) {
        if (!delivery) continue;
        let result: DeliveryStarted | string;
        try {
          const r = await api.startDelivery(agentId, messageId, delivery.repo, delivery.spec);
          result = r.needs_git ? "Has no git yet: start it on its own." : (startedOf(r.message.meta?.grill?.end_card, delivery) ?? "Didn't start.");
        } catch (e) {
          result = errorText(e);
        }
        setOutcome((o) => ({ ...o, [keyOf(delivery)]: result }));
      }
    });
  const teamLine = setup && (
    <div className="mt-3 flex items-start gap-2 text-[12.5px] text-fg-2">
      <Users className="mt-0.5 size-3.5 shrink-0 text-fg-3" />
      {teamNote(card.missing_roles)}
    </div>
  );
  const actions = (
    <>
      <ActionButton
        variant="secondary"
        className={cx("text-[12.5px]", items.some((i) => !i.delivery) && "btn-primary")}
        icon={<Eraser className="size-3.5" />}
        pending={clear.busy}
        pendingLabel="Clearing…"
        disabled={busy}
        title={card.next_message ? `Starts a fresh session and leaves "${card.next_message}" in the composer.` : "Starts a fresh session."}
        onClick={() => run(clear, () => onClear(card.next_message))}
      >
        Clear context
      </ActionButton>
      {setup && !shown && (
        <ActionButton
          variant="secondary"
          className="text-[12.5px]"
          icon={<Users className="size-3.5" />}
          pending={sendSetup.busy}
          pendingLabel="Sending…"
          disabled={busy}
          title={setup.message}
          onClick={() => run(sendSetup, async () => {
            await api.sendTeamSetup(agentId, messageId);
            setSent(true);
          })}
        >
          Set up the team with lofty
        </ActionButton>
      )}
      {setup && shown && (
        <Link to={`/agents/${setup.agent_id}`} className="font-mono text-[11.5px] text-accent hover:underline">
          Sent to lofty · open its chat
        </Link>
      )}
    </>
  );
  return (
    <div className="ml-9 rounded-2xl border border-line-strong bg-ink-850 p-4">
      {/* No repo: the plan was kept as Loft issues. */}
      <div className="font-mono text-[10.5px] uppercase tracking-wider text-fg-3">{endCardHeading(card, items.length)}</div>
      <div className="mt-2 space-y-3 divide-y divide-line [&>*:not(:first-child)]:pt-3">
        {items.map((item, i) => <SpecBlock key={item.delivery ? keyOf(item.delivery) : (item.spec?.url ?? i)} agentId={agentId} messageId={messageId} entry={i} item={item} busy={busy} run={run} starting={starting} merging={merging} grilling={grilling} outcome={item.delivery ? outcome[keyOf(item.delivery)] : undefined} showRepo={items.length > 1} note={items.length === 1 ? teamLine : undefined} extra={items.length === 1 ? actions : undefined} />)}
      </div>
      {items.length > 1 && teamLine}
      {items.length > 1 && (
        <div className="mt-3 flex flex-wrap items-center gap-2">
          {todo.length > 0 && (
            <ActionButton
              className="text-[12.5px]"
              icon={<Play className="size-3.5" />}
              pending={starting.busy}
              pendingLabel={startDeliveryLabel(true)}
              disabled={busy}
              title={todo.length === 1 ? "Starts the spec that isn't started yet, on its own Lead." : `Starts the ${todo.length} specs that aren't started yet, each on its own Lead.`}
              onClick={startAll}
            >
              {todo.length === items.length ? `Start all ${todo.length}` : `Start remaining ${todo.length}`}
            </ActionButton>
          )}
          {actions}
        </div>
      )}
      {card.next_message && <div className="mt-2 font-mono text-[10.5px] text-fg-3">Next: {card.next_message}</div>}
      <ErrorLine error={all.map((a) => a.error).find(Boolean)} className="mt-2" />
    </div>
  );
}
