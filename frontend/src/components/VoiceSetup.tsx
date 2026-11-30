import { useEffect, useRef, useState } from "react";
import { AlertTriangle, Check, Mic, MicOff } from "lucide-react";
import { api, type Whisper, type WhisperModelId } from "../lib/api";
import { useWhisper } from "../hooks/voice";
import { Dialog } from "./Dialog";
import { ActionButton } from "./ActionButton";
import { Bars, record, type Recorder } from "./Talk";
import { cx, fmtBytes } from "../lib/format";
import { errorText, useAction } from "../lib/useAction";
import { micBlocked, openTalk, talkSession, type TalkSession } from "../lib/talk";
import { announced, failedText, unavailableText, failedTitle, isSlow, MODEL_NAME, modelSize, OPEN_VOICE_SETUP, timeLeft, VOICE_CHANGED } from "../lib/voiceSetup";

/** One dialog for the whole page, opened by `openVoiceSetup`: Talk's mic and Settings. */
export function VoiceSetup() {
  const [open, setOpen] = useState<{ agent: string | null } | null>(null);
  useEffect(() => {
    const on = (e: Event) => setOpen({ agent: (e as CustomEvent<string | null>).detail });
    window.addEventListener(OPEN_VOICE_SETUP, on);
    return () => window.removeEventListener(OPEN_VOICE_SETUP, on);
  }, []);
  return open ? <SetupDialog agent={open.agent} close={() => setOpen(null)} /> : null;
}

type Step = "choose" | "download" | "try";

function SetupDialog({ agent, close }: { agent: string | null; close: () => void }) {
  const { whisper: w, refresh } = useWhisper();
  const [step, setStep] = useState<Step | null>(null);
  const [model, setModel] = useState<WhisperModelId>("large-v3-turbo");
  const act = useAction();

  // Where to start, once the status is known: a download in progress or a model that is there skips ahead.
  useEffect(() => {
    if (!w || step) return;
    setStep(w.state === "ready" ? "try" : w.state === "downloading" || w.state === "failed" ? "download" : "choose");
    if (w.state === "downloading" || w.state === "failed") setModel(w.model);
  }, [w, step]);
  // The download finished while it is on screen.
  useEffect(() => {
    if (step === "download" && w?.state === "ready") {
      window.dispatchEvent(new Event(VOICE_CHANGED));
      setStep("try");
    }
  }, [step, w?.state]);

  const start = (m: WhisperModelId) =>
    act.run(async () => {
      setModel(m);
      await api.voiceDownload(m);
      window.dispatchEvent(new Event(VOICE_CHANGED));
      setStep("download");
      refresh();
    });

  return (
    <Dialog title="Set up voice" size="lg" onClose={close} className="flex min-h-[420px] flex-col gap-4 p-5 max-sm:min-h-0">
      {!w || !step ? (
        <div aria-busy className="h-40 animate-pulse rounded-xl bg-white/[0.05]" />
      ) : w.state === "unavailable" ? (
        <Unavailable w={w} close={close} />
      ) : step === "choose" ? (
        <Choose w={w} model={model} setModel={setModel} pending={act.busy} error={act.error} start={() => start(model)} close={close} />
      ) : step === "download" ? (
        <Download w={w} model={model} start={start} pending={act.busy} error={act.error} close={close} refresh={refresh} back={(m) => { if (m) setModel(m); setStep("choose"); }} />
      ) : (
        <Try close={close} agent={agent} />
      )}
    </Dialog>
  );
}

/** This build has no voice engine (it needs CMake and LLVM to build): say why and what to run, not a download that can't work. */
function Unavailable({ w, close }: { w: Whisper; close: () => void }) {
  return (
    <>
      <div className="space-y-1.5">
        <h2 className="text-[18px] font-medium tracking-tight">Voice is off on this machine</h2>
        <p className="text-[13.5px] text-fg-2">{unavailableText(w.reason)}</p>
      </div>
      <div className="mt-auto flex items-center gap-2">
        <span className="flex-1" />
        <button className="btn" onClick={close}>Close</button>
      </div>
    </>
  );
}

function Choose({ w, model, setModel, pending, error, start, close }: { w: Whisper; model: WhisperModelId; setModel: (m: WhisperModelId) => void; pending: boolean; error: string | null; start: () => void; close: () => void }) {
  const hint = { "large-v3-turbo": "Most accurate.", small: "For weaker machines." };
  return (
    <>
      <div className="space-y-1.5">
        <h2 className="text-[18px] font-medium tracking-tight">Talk to your agents</h2>
        <p className="text-[13.5px] text-fg-2">Voice runs on this machine. Nothing you say leaves it.</p>
      </div>
      <div
        role="radiogroup"
        aria-label="Voice model"
        className="space-y-2"
        onKeyDown={(e) => {
          // Roving tabindex: the arrows move the choice, and focus with it.
          const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[e.key];
          if (!step) return;
          e.preventDefault();
          const at = w.models.findIndex((m) => m.id === model);
          const next = w.models[(at + step + w.models.length) % w.models.length];
          setModel(next.id);
          e.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]')[w.models.indexOf(next)]?.focus();
        }}
      >
        {w.models.map((m) => (
          <button
            key={m.id}
            role="radio"
            aria-checked={model === m.id}
            tabIndex={model === m.id ? 0 : -1}
            onClick={() => setModel(m.id)}
            className={cx("flex w-full items-center gap-3 rounded-xl border p-3 text-left", model === m.id ? "border-accent/60 bg-accent/10" : "border-line-strong hover:bg-white/5")}
          >
            <span className={cx("grid size-4 shrink-0 place-items-center rounded-full border", model === m.id ? "border-accent bg-accent" : "border-line-strong")}>{model === m.id && <Check className="size-3 text-ink-950" />}</span>
            <span className="min-w-0 flex-1">
              <span className="block text-[14px] font-medium">{MODEL_NAME[m.id]}</span>
              <span className="block text-[12.5px] text-fg-3">{hint[m.id]}</span>
            </span>
            <span className="font-mono text-[12px] text-fg-3">{modelSize(w, m.id)}</span>
          </button>
        ))}
      </div>
      {error && <p role="alert" className="text-[12.5px] text-bad">{error}</p>}
      <div className="mt-auto flex items-center gap-2">
        <button className="btn-ghost" onClick={close}>Not now</button>
        <span className="flex-1" />
        <ActionButton pending={pending} pendingLabel="Starting…" onClick={start}>Download {modelSize(w, model)}</ActionButton>
      </div>
    </>
  );
}

function Download({ w, model, start, pending, error, close, refresh, back }: { w: Whisper; model: WhisperModelId; start: (m: WhisperModelId) => void; pending: boolean; error: string | null; close: () => void; refresh: () => void; back: (m?: WhisperModelId) => void }) {
  const total = w.models.find((m) => m.id === model)?.bytes ?? 1;
  const done = w.downloaded_bytes ?? 0;
  // The speed since this screen began watching: a resumed part doesn't count as fast.
  const seen = useRef<{ at: number; bytes: number } | null>(null);
  if (w.state === "downloading" && !seen.current) seen.current = { at: Date.now(), bytes: done };
  if (w.state !== "downloading") seen.current = null;
  const watched = seen.current ? (Date.now() - seen.current.at) / 1000 : 0;
  const speed = seen.current && watched >= 5 ? (done - seen.current.bytes) / watched : 0;
  const slow = w.state === "downloading" && watched >= 10 && isSlow(total - done, speed);
  const cancel = useAction();
  const failed = w.state === "failed";
  return (
    <>
      <div className="space-y-1.5">
        <h2 className="text-[18px] font-medium tracking-tight">{failed ? failedTitle(w.reason) : "Downloading the voice model"}</h2>
        <p className="text-[13.5px] text-fg-2">{failed ? failedText(w.reason) : "Closing this doesn't stop it. Come back to see it finish."}</p>
      </div>
      <div className="space-y-2">
        <div role="progressbar" aria-label="Download" aria-valuemin={0} aria-valuemax={100} aria-valuenow={announced(w.progress)} className="h-2.5 overflow-hidden rounded-full bg-white/[0.08]">
          <div className={cx("h-full rounded-full transition-[width] duration-500", failed ? "bg-bad" : slow ? "bg-warn" : "bg-accent")} style={{ width: `${Math.round((w.progress ?? 0) * 100)}%` }} />
        </div>
        <p className="flex justify-between font-mono text-[11.5px] text-fg-3">
          <span>{fmtBytes(done)} of {modelSize(w, model)}</span>
          <span>{failed ? "Stopped" : timeLeft(total - done, speed)}</span>
        </p>
      </div>
      {slow && (
        <div role="status" className="flex items-start gap-2 rounded-xl border border-warn/30 bg-warn/10 p-3 text-[13px] text-warn">
          <AlertTriangle className="mt-0.5 size-4 shrink-0" />
          <span className="flex-1">This is slow, but it keeps going.{model !== "small" && " Small is a lot smaller."}</span>
          {model !== "small" && <button className="btn shrink-0" onClick={() => cancel.run(async () => { await api.voiceCancel(); refresh(); back("small"); })}>Choose Small</button>}
        </div>
      )}
      {(error || cancel.error) && <p role="alert" className="text-[12.5px] text-bad">{error ?? cancel.error}</p>}
      <div className="mt-auto flex items-center gap-2">
        {failed ? (
          <>
            <button className="btn-ghost" onClick={() => back()}>Choose another</button>
            <span className="flex-1" />
            <ActionButton pending={pending} pendingLabel="Starting…" onClick={() => start(model)}>Try again</ActionButton>
          </>
        ) : (
          <>
            <ActionButton variant="ghost" pending={cancel.busy} pendingLabel="Cancelling…" onClick={() => cancel.run(async () => { await api.voiceCancel(); refresh(); setTimeout(back, 0); })}>Cancel download</ActionButton>
            <span className="flex-1" />
            <button className="btn" onClick={close}>Close</button>
          </>
        )}
      </div>
    </>
  );
}

/** How long to listen before saying nothing was heard. */
const QUIET_MS = 10_000;

/** The mic test: say a sentence, see it transcribed. */
export function Try({ close, agent }: { close: () => void; agent: string | null }) {
  type S = { kind: "starting" } | { kind: "listening" } | { kind: "blocked"; message: string } | { kind: "failed"; message: string } | { kind: "finishing" } | { kind: "done"; text: string } | { kind: "nothing" };
  const [s, setS] = useState<S>({ kind: "starting" });
  const [heard, setHeard] = useState("");
  const [level, setLevel] = useState(0);
  const [quiet, setQuiet] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const run = useRef<{ session: TalkSession; mic: Recorder | null; timer: number } | null>(null);

  const stop = () => {
    const r = run.current;
    if (!r) return;
    clearInterval(r.timer);
    r.mic?.stop();
    r.mic = null;
  };

  useEffect(() => {
    setHeard("");
    setQuiet(false);
    setS({ kind: "starting" });
    const blocked = micBlocked(window.isSecureContext, !!navigator.mediaDevices?.getUserMedia);
    if (blocked) return setS({ kind: "blocked", message: blocked });
    const r: { session: TalkSession; mic: Recorder | null; timer: number } = { session: null!, mic: null, timer: 0 };
    r.session = talkSession(crypto.randomUUID(), api.transcribe, () => r.mic?.take() ?? new Uint8Array(), setHeard, (e) => {
      stop();
      setS({ kind: "failed", message: e.message });
    });
    run.current = r;
    let cancelled = false;
    record(setLevel).then(
      (mic) => {
        if (cancelled) return mic.stop();
        r.mic = mic;
        const started = Date.now();
        r.timer = window.setInterval(() => {
          const seconds = Math.floor((Date.now() - started) / 1000);
          r.session.tick(seconds);
          setQuiet(Date.now() - started > QUIET_MS);
        }, 1000);
        setS({ kind: "listening" });
      },
      (e: Error) => {
        if (cancelled) return;
        const denied = e.name === "NotAllowedError" || e.name === "SecurityError";
        setS(denied ? { kind: "blocked", message: "The browser blocked the microphone. Allow it for this site, then try again." } : { kind: "failed", message: e.message });
      },
    );
    return () => {
      cancelled = true;
      stop();
      r.session.discard();
    };
  }, [attempt]);

  const finish = () => {
    const r = run.current;
    if (!r) return;
    setS({ kind: "finishing" });
    const last = r.session.finish();
    stop();
    last.then(
      (text) => setS(text.trim() ? { kind: "done", text: text.trim() } : { kind: "nothing" }),
      (e) => setS({ kind: "failed", message: errorText(e) }),
    );
  };

  const retry = () => setAttempt((a) => a + 1);
  if (s.kind === "done") {
    return (
      <>
        <div className="space-y-1.5">
          <h2 className="flex items-center gap-2 text-[18px] font-medium tracking-tight"><Check className="size-5 text-good" /> Voice is ready</h2>
          <p className="text-[13.5px] text-fg-2">Loft heard:</p>
        </div>
        <p className="rounded-xl bg-white/[0.05] p-3 text-[15px]">{s.text}</p>
        <div className="mt-auto flex items-center gap-2">
          <button className="btn-ghost" onClick={retry}>Test again</button>
          <span className="flex-1" />
          <button className="btn-primary" onClick={() => { close(); openTalk(agent ?? undefined); }}><Mic className="size-3.5" /> Start talking</button>
        </div>
      </>
    );
  }
  const problem = s.kind === "blocked" || s.kind === "failed" || s.kind === "nothing";
  return (
    <>
      <div className="space-y-1.5">
        <h2 className="text-[18px] font-medium tracking-tight">Try your microphone</h2>
        <p className="text-[13.5px] text-fg-2">The voice model is installed. Say a sentence and see it written.</p>
      </div>
      {problem ? (
        <div role="alert" className="space-y-2 py-4 text-center">
          <MicOff className="mx-auto size-9 text-fg-3" />
          <p className="text-[15px] font-medium">{s.kind === "blocked" ? "Loft can't use the microphone" : s.kind === "nothing" ? "Loft heard nothing" : "Voice stopped"}</p>
          <p className="text-[13px] text-fg-2">{s.kind === "nothing" ? "Check that the right microphone is selected, then try again." : s.message}</p>
          {s.kind === "blocked" && <p className="text-[12.5px] text-good">The voice model is already installed.</p>}
        </div>
      ) : (
        <div className="space-y-3">
          <p className={cx("min-h-14 text-[17px] font-medium", heard ? "text-fg" : "text-fg-3")}>{heard || (s.kind === "starting" ? "Getting ready…" : s.kind === "finishing" ? "Finishing…" : "Start talking…")}</p>
          <Bars level={s.kind === "listening" ? level : 0} />
          {quiet && !heard && s.kind === "listening" && <p className="text-center text-[12.5px] text-warn">Nothing yet. Check that the right microphone is selected.</p>}
        </div>
      )}
      <div className="mt-auto flex items-center gap-2">
        <button className="btn-ghost" onClick={close}>Close</button>
        <span className="flex-1" />
        {problem ? <button className="btn-primary" onClick={retry}>Try again</button> : <button className="btn-primary" disabled={s.kind !== "listening"} onClick={finish}><Mic className="size-3.5" /> Done</button>}
      </div>
    </>
  );
}
