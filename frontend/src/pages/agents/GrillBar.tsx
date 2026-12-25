import { useState } from "react";
import { useNavigate } from "react-router";
import { ArrowDownToLine, Maximize2, MessagesSquare, Pause, Play, Send, Square } from "lucide-react";
import { api, grillError, type Agent, type GrillSession } from "../../lib/api";
import { cx } from "../../lib/format";
import { ConfirmDialog } from "../../components/Dialog";
import { interviewPath, nextQuestion, questionAnchor, roundWait } from "../../lib/interview";
import { RunIndicator, RunTimer } from "../../components/RunTimer";
import { useNow } from "../../lib/useNow";
import { ActionButton } from "../../components/ActionButton";
import { ErrorLine } from "../../components/Callout";
import { useAction } from "../../lib/useAction";
import { sendRound, useNoteDraft } from "./RoundNote";

/** The round bar above the composer: which round, how much of it is answered, and Send / Pause / Resume / End (the app's buttons, same endpoint).
 * Before the first round only End: a grill still preparing can be stopped (a UI grill holds its spec's Start delivery).
 * In the chat it also opens the full-screen interview. `fullScreen`: the modal's sticky footer instead, progress on the left and
 * End interview, Pause and Send round (primary, furthest from End) on the right; the title and close are the modal's header.
 * While the agent prepares a round, the progress gives way to the agent's live run line, or says the run stopped. */
type Command = "send" | "pause" | "resume" | "end";

export function GrillBar({ agent, session, fullScreen = false }: { agent: Agent; session: GrillSession; fullScreen?: boolean }) {
  const navigate = useNavigate();
  const [confirming, setConfirming] = useState(false);
  const commanding = useAction();
  // The command running, so its button shows the spinner.
  const [command, setCommand] = useState<Command | null>(null);
  const paused = session.state === "paused";
  const preparing = session.state === "preparing";
  const busy = commanding.busy;

  const send = (c: Command) => {
    if (busy) return;
    setCommand(c);
    return commanding.run(async () => {
      // Send round takes the round's note with it, from wherever it was written.
      await (c === "send" ? sendRound(session) : api.grillCommand(session.session_id, c));
      setConfirming(false);
    });
  };

  const answered = session.answered ?? 0;
  const total = session.total ?? 0;
  const next = nextQuestion(session);
  const draft = useNoteDraft(session.session_id, session.waiting ? null : session.round);
  const noted = !!draft.text.trim() || draft.images.length > 0;
  // Ticks only while a wait has no run, so the grace runs out into "Stopped" on its own.
  const now = useNow(1000, !agent.running && (session.round == null || session.waiting));
  const wait = roundWait(session, !!agent.running, now);
  // Before its run reports in, the wait counts from the round's send (the session's last change).
  const since = agent.running ? agent.last_run_at : session.updated_at;
  const where =
    wait ? wait.text
    : (next ? `Round ${session.round} · Question ${next.n} of ${next.total}` : `Round ${session.round} · all ${total} answered`) + (noted ? " · with a note" : "");

  // Scrolls to the first unanswered question's card and flashes it, so a long chat never loses the round.
  const jump = () => {
    if (!next || session.round == null) return;
    const card = document.querySelector<HTMLElement>(`[data-grill-question="${CSS.escape(questionAnchor(session.session_id, session.round, next.id))}"]`);
    if (!card) return;
    const still = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    card.scrollIntoView({ behavior: still ? "auto" : "smooth", block: "center" });
    card.querySelector("textarea")?.focus({ preventScroll: true });
    card.animate([{ boxShadow: "0 0 0 2px var(--color-accent)" }, { boxShadow: "0 0 0 2px transparent" }], { duration: 1800, easing: "ease-out" });
  };
  const pct = total ? Math.round((answered / total) * 100) : 0;
  const progress = session.round != null && !session.waiting && (
    <div className="mt-1.5 h-1 overflow-hidden rounded-full bg-white/[0.06]" role="progressbar" aria-valuenow={answered} aria-valuemin={0} aria-valuemax={total}>
      <div className={cx("h-full rounded-full transition-all", paused ? "bg-warn" : "bg-accent")} style={{ width: `${pct}%` }} />
    </div>
  );

  // Icon-only on narrow screens; in the footer Send round keeps its label, and the others drop theirs only at phone
  // width, where they become 44px touch targets.
  const label = fullScreen ? "max-sm:hidden" : "max-md:hidden";
  const iconOnly = fullScreen ? "max-sm:size-11 max-sm:justify-center max-sm:p-0" : undefined;
  const sendButton = session.round != null && !session.waiting && (
    <ActionButton
      variant={fullScreen ? "primary" : "secondary"}
      className={cx("shrink-0", fullScreen && "max-sm:h-11")}
      icon={<Send className="size-3" />}
      pending={busy && command === "send"}
      pendingLabel={<span className={fullScreen ? undefined : label}>Sending…</span>}
      onClick={() => send("send")}
      disabled={busy}
      aria-label="Send round"
      title={noted ? "Send your answers and your note to the agent" : "Send your answers to the agent"}
    >
      <span className={fullScreen ? undefined : label}>Send round</span>
    </ActionButton>
  );
  const pauseButton = !preparing && (
    <ActionButton
      variant="secondary"
      className={cx("shrink-0", iconOnly)}
      icon={paused ? <Play className="size-3 fill-current" /> : <Pause className="size-3 fill-current" />}
      pending={busy && (command === "pause" || command === "resume")}
      pendingLabel={<span className={label}>{command === "resume" ? "Resuming…" : "Pausing…"}</span>}
      onClick={() => send(paused ? "resume" : "pause")}
      disabled={busy}
      aria-label={paused ? "Resume" : "Pause"}
      title={paused ? "Resume" : "Pause"}
    >
      <span className={label}>{paused ? "Resume" : "Pause"}</span>
    </ActionButton>
  );
  const endButton = (
    <button className={cx("btn shrink-0", iconOnly)} onClick={() => setConfirming(true)} disabled={busy} aria-label="End interview" title="End interview">
      <Square className="size-3 fill-current" /> <span className={label}>End interview</span>
    </button>
  );

  return (
    <>
      {fullScreen ? (
        <div className="flex items-center gap-3">
          <div className="min-w-0 flex-1">
            {wait?.kind === "live" ? (
              <RunIndicator running startedAt={since} status={wait.text} />
            ) : (
              <div className="truncate font-mono text-[11px] text-fg-3" role="status">
                {paused && <span className="mr-1.5 inline-block size-1.5 rounded-full bg-warn align-middle" aria-hidden="true" />}
                {paused && !wait && <span className="text-warn">Paused · </span>}
                {wait?.kind === "paused" ? <span className="text-warn">{where}</span> : where}
              </div>
            )}
            {progress}
          </div>
          {endButton}
          {pauseButton}
          {sendButton}
        </div>
      ) : (
      <div className={cx("mb-3 flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border px-3 py-2", paused ? "border-warn/30 bg-warn/[0.07]" : "border-accent/25 bg-accent/[0.05]")}>
        <MessagesSquare className={cx("size-4 shrink-0", paused ? "text-warn" : "text-accent")} />
        <div className="min-w-0 flex-1 basis-40">
          <div className="truncate text-[13px] text-fg">
            {paused ? "Interview paused" : "Interview"} · <span className="text-fg-2">{session.topic}</span>
          </div>
          <div className="truncate font-mono text-[11px] text-fg-3">
            {wait?.kind === "live" && (
              <span aria-hidden="true">
                <span className="inline-block text-accent motion-safe:animate-star">✻</span> <RunTimer startedAt={since} /> ·{" "}
              </span>
            )}
            {/* The one live region: the text only, never the ticking timer. */}
            <span role="status">{where}</span>
          </div>
          {progress}
        </div>
        {/* The buttons wrap below the text when the chat is narrow, so "Question N of M" stays readable. */}
        <div className="ml-auto flex shrink-0 items-center gap-2">
        {next && (
          <button className="btn shrink-0" onClick={jump} aria-label="Jump to questions" title={`Go to question ${next.n}, the first without an answer`}>
            <ArrowDownToLine className="size-3" /> <span className="max-md:hidden">Jump to questions</span>
          </button>
        )}
        {sendButton}
        {pauseButton}
        {endButton}
        <button className="btn-ghost shrink-0" onClick={() => navigate(interviewPath(session.agent_id), { state: { fromChat: true } })} aria-label="Full screen" title="Answer full screen">
          <Maximize2 className="size-3" />
        </button>
        </div>
      </div>
      )}
      <ErrorLine error={commanding.error && grillError(commanding.error)} className={fullScreen ? "mt-1" : "-mt-2 mb-2"} />

      {confirming && (
        <ConfirmDialog
          title="End the interview?"
          body={preparing ? "The agent stops preparing the first round." : "The rounds stop now. What you sent is kept, and the agent writes a summary of what was covered."}
          cancelLabel="Keep going"
          confirmLabel="End interview"
          pendingLabel="Ending…"
          danger
          pending={busy}
          onConfirm={() => send("end")}
          onClose={() => setConfirming(false)}
        />
      )}
    </>
  );
}
