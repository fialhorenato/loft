import { useEffect, useState } from "react";
import { Mic } from "lucide-react";
import { api, type Whisper } from "../lib/api";
import { useCheck } from "../lib/useCheck";
import { useAction } from "../lib/useAction";
import { CheckButton, SettingsCard } from "../components/SettingsCard";
import { ActionButton, DANGER } from "../components/ActionButton";
import { ConfirmDialog } from "../components/Dialog";
import { fmtBytes } from "../lib/format";
import { onVoiceChanged, announced, isDownloading, MODEL_NAME, modelSize, openVoiceSetup, sentence, unavailableText, VOICE_CHANGED } from "../lib/voiceSetup";

/** Settings → Voice on this Mac: whether Talk in the browser can be transcribed here, and where its cleanup runs. */
export function VoiceOnThisMac() {
  const { data: status, busy, err, run, loading } = useCheck(api.voiceStatus);
  // "Set up voice" started a download, or finished one, from the dialog.
  useEffect(() => onVoiceChanged(run), [run]);
  const downloading = isDownloading(status?.whisper);
  useEffect(() => {
    if (!downloading) return;
    const t = setInterval(run, 1000);
    return () => clearInterval(t);
  }, [downloading, run]);
  // Windows and Linux: Whisper transcribes on this machine.
  if (status?.whisper && !err) return <OnThisMachine w={status.whisper} run={run} busy={busy} />;
  return (
    <SettingsCard
      id="voice"
      title="Voice on this Mac"
      description="Talk in the browser sends your voice to this Mac, which turns it into text with Apple's speech model, then tidies it up."
      action={<CheckButton busy={busy} onClick={run} icon={Mic} />}
      error={err}
      loading={loading}
    >
      {/* Only one answer shows: a failed re-check, not it above the old status. */}
      {status && !err && (
        <dl className="space-y-3 text-[13px] [overflow-wrap:anywhere]">
          <div>
            <dt className="text-fg-3">Speech recognition</dt>
            <dd className={status.speech.ready ? "text-good" : "text-bad"}>{status.speech.text}</dd>
          </div>
          <div>
            <dt className="text-fg-3">Cleanup</dt>
            <dd>
              <span className={status.cleanup.on_device ? "text-good" : "text-fg"}>On-device model: {status.cleanup.text}</span>
              <span className="block text-[12.5px] text-fg-3">
                {status.cleanup.on_device ? "Cleanup runs on this Mac." : "Cleanup uses Claude's Haiku instead; Talk still works."}
              </span>
            </dd>
          </div>
        </dl>
      )}
    </SettingsCard>
  );
}

/** Settings → Voice on this machine (Windows and Linux): the model that transcribes here, with its choices. */
function OnThisMachine({ w, run, busy }: { w: Whisper; run: () => void; busy: boolean }) {
  const act = useAction();
  const [removing, setRemoving] = useState(false);
  const other = w.models.find((m) => m.id !== w.model)!;
  // The model on screen is the one that works; another may download beside it (`switching`).
  const sw = w.switching;
  const dl = w.state === "downloading" ? { model: w.model, progress: w.progress, downloaded_bytes: w.downloaded_bytes } : sw && !sw.reason ? sw : null;
  const change = (f: () => Promise<unknown>) =>
    act.run(async () => {
      await f();
      window.dispatchEvent(new Event(VOICE_CHANGED));
      run();
    });
  const line = {
    ready: `${MODEL_NAME[w.model]} model (${modelSize(w, w.model)}) is installed.`,
    downloading: `Downloading the ${MODEL_NAME[w.model]} model…`,
    failed: `The ${MODEL_NAME[w.model]} model failed: ${sentence(w.reason)}`,
    not_installed: "Voice isn't set up yet.",
    unavailable: `Voice is off: ${unavailableText(w.reason)}`,
  }[w.state];
  return (
    <SettingsCard
      id="voice"
      title="Voice on this machine"
      description="Talk in the browser turns your voice into text on this machine, with Whisper. Nothing you say leaves it."
      action={<CheckButton busy={busy} onClick={run} icon={Mic} />}
      error={act.error}
    >
      <p className={w.state === "ready" ? "text-[13px] text-good" : w.state === "failed" || w.state === "unavailable" ? "text-[13px] text-bad" : "text-[13px] text-fg-2"}>{line}</p>
      {dl && (
        <div className="space-y-2">
          {w.state === "ready" && <p className="text-[13px] text-fg-2">Downloading the {MODEL_NAME[dl.model]} model. {MODEL_NAME[w.model]} keeps working until it is ready.</p>}
          <div role="progressbar" aria-label="Download" aria-valuemin={0} aria-valuemax={100} aria-valuenow={announced(dl.progress)} className="h-2 overflow-hidden rounded-full bg-white/[0.08]">
            <div className="h-full rounded-full bg-accent transition-[width] duration-500" style={{ width: `${Math.round((dl.progress ?? 0) * 100)}%` }} />
          </div>
          <p className="font-mono text-[11.5px] text-fg-3">{fmtBytes(dl.downloaded_bytes ?? 0)} of {modelSize(w, dl.model)}</p>
        </div>
      )}
      {sw?.reason && <p role="alert" className="text-[13px] text-bad">The {MODEL_NAME[sw.model]} download failed: {sentence(sw.reason)}</p>}
      <div className="flex flex-wrap gap-2">
        {(w.state === "not_installed" || w.state === "failed" || w.state === "unavailable") && <button className="btn-primary" onClick={() => openVoiceSetup()}>Set up voice</button>}
        {dl && <ActionButton variant="secondary" pending={act.busy} onClick={() => change(api.voiceCancel)}>Cancel</ActionButton>}
        {w.state === "ready" && (
          <>
            <button className="btn" onClick={() => openVoiceSetup()}>Test the microphone</button>
            {/* The old model keeps working until the new one is there (the server chooses it once installed). */}
            {!dl && <ActionButton variant="secondary" pending={act.busy} onClick={() => change(() => (other.installed ? api.voiceChoose(other.id) : api.voiceDownload(other.id)))}>
              {sw?.reason ? "Try again: " : ""}Switch to {MODEL_NAME[other.id]} ({modelSize(w, other.id)})
            </ActionButton>}
            <button className={DANGER} disabled={!!dl} onClick={() => setRemoving(true)}>Remove voice model</button>
          </>
        )}
      </div>
      {removing && (
        <ConfirmDialog
          title="Remove the voice model?"
          body={`Talk stops working until you set voice up again. Setting it up downloads ${modelSize(w, w.model)}.`}
          confirmLabel="Remove"
          danger
          pending={act.busy}
          error={act.error}
          onConfirm={() => change(api.voiceRemove).then(() => setRemoving(false))}
          onClose={() => setRemoving(false)}
        />
      )}
    </SettingsCard>
  );
}
