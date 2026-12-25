import { useEffect, useRef, useState, type CSSProperties, type RefObject } from "react";
import { useLocation, useNavigate } from "react-router";
import { ArrowLeft, X } from "lucide-react";
import type { Agent, GrillSession } from "../../lib/api";
import { hopTo, interviewShows, roundWait, stopPageOverscroll } from "../../lib/interview";
import { useNow } from "../../lib/useNow";
import { Dialog } from "../../components/Dialog";
import { GrillBar } from "./GrillBar";
import { QuestionCard } from "./GrillRound";
import { RoundNote } from "./RoundNote";

/**
 * The open interview in a modal over the chat (`?interview=1`), sized like the issue modal and full screen at phone
 * width: the round bar (progress, Send round, Pause, End) and the round's question cards and Round note, the same ones
 * the chat shows, so their Drafts are shared with it. The header is the title and ✕; the round bar is a sticky footer.
 * Esc, Back or ✕ return to the chat, still mounted behind it; it closes by itself when the interview ends, like the app's.
 * While the agent prepares a round, skeleton question cards hold the round's place and the footer shows its live run line.
 */
export function InterviewView({ agent, session }: { agent: Agent; session: GrillSession | null }) {
  const navigate = useNavigate();
  const { state } = useLocation();
  const shows = interviewShows(session);
  const aboveKeyboard = useAboveKeyboard();
  const now = useNow(1000, shows === "waiting" && !agent.running);
  // Opened from the chat's button: Back, so the chat's history entry is the one left. A direct link: drop the param.
  const fromChat = !!(state as { fromChat?: boolean } | null)?.fromChat;
  const close = () => (fromChat ? navigate(-1) : navigate(`/agents/${agent.id}`, { replace: true }));
  const closeRef = useRef(close);
  closeRef.current = close;
  const fields = useRef<HTMLDivElement>(null);

  // Only an interview seen open here closes the modal: on a direct load the session is still on its way.
  const seen = useRef(false);
  useEffect(() => {
    if (shows !== "none") seen.current = true;
    else if (seen.current) closeRef.current();
  }, [shows]);

  // No page bounce or pull-to-refresh in iPhone Safari while open; the dialog (the scroller) has overscroll-none too, or it bounces on its own and drags its sticky header down. The list itself still scrolls.
  useEffect(() => stopPageOverscroll(document), []);

  return (
    <Dialog title={`Interview with ${agent.name}`} size="page" id={BOX}
      // A column, so a short round still puts the footer at the bottom. At phone width: fields at 16px, or iOS Safari zooms the page in on focus and
      // leaves the footer cut off, with their placeholders on one line (a one-row field would show a sliver of a second);
      // scroll padding, so a field scrolled into view clears the sticky header and footer.
      className="flex overscroll-none scroll-pt-28 scroll-pb-24 flex-col max-sm:[&_.input]:text-base max-sm:[&_.input]:placeholder:truncate"
      onClose={() => closeRef.current()} style={aboveKeyboard}>
      {/* Header and footer opaque, no backdrop blur: a filter would trap the End confirmation's fixed overlay inside them. */}
      <div className="sticky top-0 z-10 shrink-0 border-b border-line bg-ink-950">
        <div className="mx-auto flex max-w-3xl items-start gap-3 px-4 py-3">
          <div className="min-w-0 flex-1">
            <h1 className="truncate text-[13px] text-fg">Interview with {agent.name}</h1>
            {session && shows !== "none" && <p className="mt-0.5 line-clamp-2 text-[13px] text-fg-2" title={session.topic}>{session.topic}</p>}
          </div>
          <button className="btn-ghost hit-44 -mr-2 size-7 shrink-0 justify-center p-0" onClick={close} aria-label="Close" title="Close (Esc)">
            <X className="size-4" />
          </button>
        </div>
        <Hop step={-1} fields={fields} />
      </div>

      <div ref={fields} className="mx-auto w-full max-w-3xl flex-1 space-y-3 px-4 py-4">
        {shows === "round" && session ? (
          <>
            {(session.questions ?? []).map((q, i) => (
              <QuestionCard key={q.id} n={i + 1} q={q} agentId={agent.id} sessionId={session.session_id} round={session.round!} />
            ))}
            {/* After the questions, as on the chat's round; Send round in the bar above takes it along. */}
            <RoundNote key={`${session.session_id}:${session.round}`} agentId={agent.id} sessionId={session.session_id} round={session.round!} card />
          </>
        ) : shows === "waiting" && session ? (
          roundWait(session, !!agent.running, now)?.kind === "stopped" ? (
            <p className="py-16 text-[15px] text-fg-3" role="status">
              {agent.name} stopped before the round was ready. Ask it in the chat to carry on, or end the interview.
            </p>
          ) : (
            <div className="space-y-3" aria-busy="true" aria-label="Preparing the round">
              {[0, 1, 2].map((i) => (
                <div key={i} className="space-y-2.5 rounded-xl border border-line bg-ink-900/70 p-3">
                  <div className="skeleton h-4 w-3/4 rounded" />
                  <div className="skeleton h-3 w-1/2 rounded" />
                  <div className="skeleton h-16 rounded-lg" />
                </div>
              ))}
            </div>
          )
        ) : (
          <div className="space-y-3 py-16 text-[15px] text-fg-3">
            <p>No interview is open with {agent.name}.</p>
            <button className="btn" onClick={close}>
              <ArrowLeft className="size-3.5" /> Back to chat
            </button>
          </div>
        )}
      </div>

      {session && shows !== "none" && (
        <div className="sticky bottom-0 z-10 shrink-0 border-t border-line bg-ink-950 pb-[env(safe-area-inset-bottom)]">
          <div className="mx-auto max-w-3xl px-4 py-3">
            <GrillBar agent={agent} session={session} fullScreen />
          </div>
          <Hop step={1} fields={fields} />
        </div>
      )}
    </Dialog>
  );
}

const BOX = "interview-modal";

/**
 * iPhone Safari's ↑ and ↓ above the keyboard skip a field whose middle is hidden (behind the header or footer, or
 * scrolled out of the box: WebKit hit-tests it), so they stopped at the first answer off screen. The header and the
 * footer each hold an invisible field that is always on screen, so ↑ (header) or ↓ (footer) always reach one: it passes
 * focus on to the answer field before or after the one just left. Touch screens only: Tab on a desktop never stops here.
 * Safari's arrows can't be told apart from Tab, so on a touch screen with a hardware keyboard Shift+Tab stops at the
 * first answer (Esc still closes). It stays focusable despite aria-hidden: Safari's arrows only stop on a field they
 * can focus, and VoiceOver skips it.
 */
export function Hop({ step, fields }: { step: 1 | -1; fields: RefObject<HTMLDivElement | null> }) {
  return (
    <input
      aria-hidden
      className="absolute left-0 top-0 hidden size-px text-base opacity-0 [@media(pointer:coarse)]:block"
      onFocus={(e) => {
        const all = [...(fields.current?.querySelectorAll("textarea") ?? [])];
        const to = hopTo(all, e.relatedTarget as HTMLTextAreaElement | null, step);
        if (to) to.focus();
        else e.currentTarget.blur();
      }}
    />
  );
}

/**
 * At phone width, where the modal is the whole screen: the box fits the visible part of the screen (the visual
 * viewport), so with the keyboard up the sticky footer sits right above it. iOS Safari also scrolls the page itself to
 * show a focused field, which moves the fixed modal up and its header off screen; the page is scrolled back, and the
 * focused field is scrolled into view inside the box instead, clear of the header and footer.
 */
function useAboveKeyboard(): CSSProperties | undefined {
  const [style, setStyle] = useState<CSSProperties>();
  useEffect(() => {
    const vv = window.visualViewport;
    if (!vv) return;
    const phone = window.matchMedia("(max-width: 639px)");
    // Two frames: the box's new height is laid out by then.
    const reveal = () =>
      requestAnimationFrame(() =>
        requestAnimationFrame(() => {
          const f = document.activeElement;
          if (phone.matches && f instanceof HTMLElement && f.closest(`#${BOX}`)) f.scrollIntoView({ block: "nearest" });
        }),
      );
    const fit = () => {
      if (phone.matches && window.scrollY) window.scrollTo(0, 0);
      setStyle(phone.matches ? { position: "absolute", left: 0, top: vv.offsetTop, height: vv.height } : undefined);
      reveal();
    };
    fit();
    vv.addEventListener("resize", fit);
    vv.addEventListener("scroll", fit);
    document.addEventListener("focusin", reveal);
    return () => {
      vv.removeEventListener("resize", fit);
      vv.removeEventListener("scroll", fit);
      document.removeEventListener("focusin", reveal);
    };
  }, []);
  return style;
}
