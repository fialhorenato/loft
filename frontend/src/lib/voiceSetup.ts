/** Voice on Windows and Linux: the pieces of "Set up voice" that need no browser (the dialog is components/VoiceSetup.tsx). */
import type { UpdateStatus, VoiceEngine, VoiceStatus, Whisper } from "./api.ts";
import { fmtBytes } from "./format.ts";

/** Opens "Set up voice"; `agent` is who Talk starts with once it is done. */
export const OPEN_VOICE_SETUP = "loft:voice-setup";
/** Fired when the model changes (set up, removed), so a composer's mic follows. */
export const VOICE_CHANGED = "loft:voice-changed";

export function openVoiceSetup(agent: string | null = null) {
  window.dispatchEvent(new CustomEvent(OPEN_VOICE_SETUP, { detail: agent }));
}

/** Talk can't start: this is Windows or Linux (a Mac's status has no `whisper`) and the model isn't ready. */
export function needsSetup(v: VoiceStatus | null | undefined): boolean {
  return !!v?.whisper && v.whisper.state !== "ready";
}

/** "190 MB" for a model: the sizes on the buttons. */
export function modelSize(w: Whisper, id: string): string {
  const m = w.models.find((m) => m.id === id);
  return m ? fmtBytes(Math.round(m.bytes / 1e6) * 1e6) : "";
}

export const MODEL_NAME = { "large-v3-turbo": "Recommended", small: "Small" } as const;

/** "about 2 min left", from the bytes still to come and the speed so far; "" until there is a speed to go by. */
export function timeLeft(remaining: number, bytesPerSecond: number): string {
  if (!(bytesPerSecond > 0) || remaining <= 0) return "";
  const s = remaining / bytesPerSecond;
  if (s < 10) return "a few seconds left";
  if (s < 90) return `about ${Math.round(s / 10) * 10} s left`;
  return `about ${Math.round(s / 60)} min left`;
}

/** A download this slow (bytes/s) will take more than a quarter of an hour: Small is offered. */
export function isSlow(remaining: number, bytesPerSecond: number): boolean {
  return bytesPerSecond > 0 && remaining / bytesPerSecond > 15 * 60;
}

/** A reason from the server is a sentence: "couldn't reach…" reads as "Couldn't reach…." (one full stop). */
export function sentence(s: string | undefined): string {
  return s ? s[0].toUpperCase() + s.slice(1).replace(/\.?$/, ".") : "";
}

/** What a failed download says, and what Try again does: a rejected file (checksum, size) is thrown away, so it starts over. */
export function failedText(reason: string | undefined): string {
  const again = reason?.includes("thrown away") ? "Try again starts the download over." : "Try again picks up where it stopped.";
  return `${sentence(reason)} ${again}`;
}

/** A model is on its way, the chosen one or another beside a working one: the status changes by itself. */
export function isDownloading(w: Whisper | null | undefined): boolean {
  return w?.state === "downloading" || (w?.state === "ready" && !!w.switching && !w.switching.reason);
}

/** What a screen reader hears of a download: 0, 25, 50, 75 or 100 percent, not every second's change. */
export function announced(progress: number | undefined): number {
  return Math.min(100, Math.floor(Math.max(0, progress ?? 0) * 4) * 25);
}

/** Runs `fn` whenever the voice model changes (VOICE_CHANGED); returns how to stop. */
export function onVoiceChanged(fn: () => void): () => void {
  window.addEventListener(VOICE_CHANGED, fn);
  return () => window.removeEventListener(VOICE_CHANGED, fn);
}

/** Settings' "On this page" title for a card: the voice card says "this machine" where Whisper transcribes. */
export function sectionTitle(id: string, title: string, onThisMachine: boolean): string {
  return id === "voice" && onThisMachine ? "Voice on this machine" : title;
}

/** The title of a failed screen: a model that downloaded but wouldn't load isn't "the download". */
export function failedTitle(reason: string | undefined): string {
  return reason?.toLowerCase().startsWith("couldn't load") ? "Voice couldn't start" : "The download didn't finish";
}

/** Why this build has no voice: the server's reason as a sentence ("This build has no voice engine. … run ./setup.sh …."). */
export function unavailableText(reason: string | undefined): string {
  return sentence(reason) || "Voice isn't installed in this build.";
}

/** Where "Install voice" is: the tools to get, the build to start, the build running, Loft restarting, or the build failed. */
export type InstallStep = "tools" | "ready" | "building" | "restarting" | "failed";

/** The step the status gives (`down`: Loft doesn't answer, which is a restart while a build was on). The dialog
 * reopens at this step. */
export function installStep(e: VoiceEngine, u: UpdateStatus | null, down: boolean): InstallStep {
  if (down) return "restarting";
  if (u?.phase === "restart") return "restarting";
  if (u?.phase === "updating") return "building";
  if (u?.phase === "error" && !e.built) return "failed";
  return missingTools(e).length ? "tools" : "ready";
}

/** What isn't here yet, by the names the dialog uses ("LLVM" is libclang). */
export function missingTools(e: VoiceEngine): string[] {
  return [!e.cmake && "CMake", !e.compiler && "C++ compiler", !e.libclang && "LLVM"].filter((t): t is string => !!t);
}

/** "Still missing: LLVM." after Check again. */
export function stillMissing(e: VoiceEngine): string {
  return `Still missing: ${missingTools(e).join(", ")}.`;
}

/** Whether `command` is one to run (not the "install … with your package manager" line for an OS Loft doesn't know). */
export function isCommand(command: string): boolean {
  return /^(sudo |winget )/.test(command);
}

/** A failed build in one plain line, from what the build said. */
export function buildReason(error: string | null): string {
  const e = (error ?? "").toLowerCase();
  if (e.includes("libclang")) return "The build couldn't find libclang, part of LLVM.";
  if (e.includes("cmake")) return "The build couldn't find CMake.";
  return "The build didn't finish.";
}

/** The end of the build's message: its last two lines. */
export function logTail(error: string | null): string {
  return (error ?? "").split("\n").filter((l) => l.trim()).slice(-2).join("\n").trimStart();
}

/** The Restarting row while agents run: Loft restarts when they finish, as an update does. "" when none does. */
export function restartWaits(u: UpdateStatus | null): string {
  const n = u?.running_agents ?? 0;
  return u?.phase === "restart" && n > 0 ? `Waits for ${n} agent${n === 1 ? " to finish its run" : "s to finish their runs"}.` : "";
}

/** The line under "Installing voice" in the Restarting step: Loft is up and waiting for agents, or really down. */
export function restartLine(down: boolean, waits: boolean): string {
  return waits && !down
    ? "Voice is built. Loft restarts once your agents finish their runs; the chat is away for about a minute then."
    : "Loft is restarting. The chat is away for about a minute, then this goes on by itself.";
}
