import { test } from "node:test";
import assert from "node:assert/strict";
import { sectionTitle, onVoiceChanged, VOICE_CHANGED, announced, isDownloading, isSlow, sentence, failedText, failedTitle, unavailableText, modelSize, needsSetup, timeLeft, installStep, missingTools, stillMissing, isCommand, buildReason, logTail, restartWaits, restartLine } from "../src/lib/voiceSetup.ts";
import type { UpdateStatus, VoiceEngine, VoiceStatus, Whisper } from "../src/lib/api.ts";

const base = { speech: { ready: false, text: "" }, cleanup: { on_device: false, text: "" } };
const whisper = (state: Whisper["state"]): Whisper => ({
  state,
  model: "large-v3-turbo",
  models: [{ id: "large-v3-turbo", bytes: 574_041_195, recommended: true, installed: false }, { id: "small", bytes: 190_085_487, recommended: false, installed: false }],
});

test("only Windows and Linux without a ready model need the setup", () => {
  assert.equal(needsSetup(null), false);
  assert.equal(needsSetup({ ...base } as VoiceStatus), false, "a Mac has no whisper");
  for (const s of ["not_installed", "downloading", "failed"] as const) assert.equal(needsSetup({ ...base, whisper: whisper(s) }), true, s);
  assert.equal(needsSetup({ ...base, whisper: whisper("ready") }), false);
});

test("model sizes read as the buttons do", () => {
  assert.equal(modelSize(whisper("not_installed"), "large-v3-turbo"), "574 MB");
  assert.equal(modelSize(whisper("not_installed"), "small"), "190 MB");
});

test("time left and a slow download", () => {
  assert.equal(timeLeft(100, 0), "");
  assert.equal(timeLeft(5e6, 1e6), "a few seconds left");
  assert.equal(timeLeft(300e6, 5e6), "about 60 s left");
  assert.equal(timeLeft(500e6, 1e6), "about 8 min left");
  assert.equal(isSlow(500e6, 1e6), false);
  assert.equal(isSlow(500e6, 0.3e6), true);
  assert.equal(isSlow(500e6, 0), false, "no speed yet");
});

test("a reason starts with a capital", () => {
  assert.equal(sentence("the download stalled"), "The download stalled.");
  assert.equal(sentence("couldn't reach the server."), "Couldn't reach the server.");
  assert.equal(sentence(undefined), "");
});

test("a switch in progress keeps the status polled; a failed one does not", () => {
  assert.equal(isDownloading(null), false);
  assert.equal(isDownloading(whisper("downloading")), true);
  assert.equal(isDownloading({ ...whisper("ready"), switching: { model: "small", progress: 0.2 } }), true);
  assert.equal(isDownloading({ ...whisper("ready"), switching: { model: "small", reason: "x" } }), false);
  assert.equal(isDownloading({ ...whisper("ready"), switching: null }), false);
});

test("a download is announced in quarters", () => {
  assert.deepEqual([undefined, 0.1, 0.25, 0.49, 0.5, 0.99, 1].map(announced), [0, 0, 25, 25, 50, 75, 100]);
});

test("a listener hears the voice model change until it stops", () => {
  const g = globalThis as unknown as { window: EventTarget };
  g.window = new EventTarget();
  let n = 0;
  const stop = onVoiceChanged(() => n++);
  window.dispatchEvent(new Event(VOICE_CHANGED));
  stop();
  window.dispatchEvent(new Event(VOICE_CHANGED));
  assert.equal(n, 1);
});

test("only the voice entry follows the machine", () => {
  assert.equal(sectionTitle("voice", "Voice on this Mac", true), "Voice on this machine");
  assert.equal(sectionTitle("voice", "Voice on this Mac", false), "Voice on this Mac");
  assert.equal(sectionTitle("push", "Push notifications", true), "Push notifications");
});

test("a failed download reads as two sentences, and only says it resumes when a part was kept", () => {
  assert.equal(failedText("the download stalled"), "The download stalled. Try again picks up where it stopped.");
  assert.equal(
    failedText("the downloaded file's checksum doesn't match, so it was thrown away"),
    "The downloaded file's checksum doesn't match, so it was thrown away. Try again starts the download over.",
  );
});

test("a model that won't load is not called a download", () => {
  assert.equal(failedTitle("couldn't load the voice model, so it was thrown away: oom"), "Voice couldn't start");
  assert.equal(failedTitle("the download stalled"), "The download didn't finish");
  assert.match(failedText("couldn't load the voice model, so it was thrown away: oom"), /starts the download over/);
});

test("a build without the voice engine says why, as a sentence", () => {
  assert.equal(unavailableText("voice isn't installed in this build. Run ./setup.sh"), "Voice isn't installed in this build. Run ./setup.sh.");
  assert.equal(unavailableText(undefined), "Voice isn't installed in this build.");
  assert.equal(needsSetup({ whisper: { state: "unavailable", model: "small", models: [] } } as unknown as VoiceStatus), true);
});

const engine = (o: Partial<VoiceEngine> = {}): VoiceEngine => ({ on: false, built: false, cmake: true, libclang: true, compiler: true, command: "sudo apt-get install -y cmake", size: "about 850 MB", ...o });
const update = (o: Partial<UpdateStatus> = {}): UpdateStatus => ({ phase: "up_to_date", current: "abc", latest: null, running_agents: 0, error: null, why: null, ...o });

test("the install step follows the status: tools, ready, building, restarting, failed", () => {
  assert.equal(installStep(engine({ libclang: false }), update(), false), "tools");
  assert.equal(installStep(engine(), update(), false), "ready");
  assert.equal(installStep(engine({ on: true }), update({ phase: "updating" }), false), "building");
  assert.equal(installStep(engine({ on: true }), update({ phase: "restart" }), false), "restarting");
  assert.equal(installStep(engine(), null, true), "restarting", "Loft doesn't answer while it restarts");
  assert.equal(installStep(engine(), update({ phase: "error", error: "error: libclang" }), false), "failed");
  assert.equal(installStep(engine({ built: true }), update({ phase: "error" }), false), "ready", "an update's error isn't voice's when it is built");
});

test("missing tools are named, and a command is told from a hint", () => {
  assert.deepEqual(missingTools(engine({ cmake: false, libclang: false })), ["CMake", "LLVM"]);
  assert.equal(stillMissing(engine({ libclang: false })), "Still missing: LLVM.");
  assert.equal(isCommand("sudo dnf install -y cmake"), true);
  assert.equal(isCommand("winget install -e --id LLVM.LLVM"), true);
  assert.equal(isCommand("install CMake, a C++ compiler and libclang with your package manager"), false);
});

test("a failed build says why in a line, then shows the last two lines of its log", () => {
  assert.equal(buildReason("error: Unable to find libclang"), "The build couldn't find libclang, part of LLVM.");
  assert.equal(buildReason("failed to run cmake"), "The build couldn't find CMake.");
  assert.equal(buildReason(null), "The build didn't finish.");
  assert.equal(logTail("a\nb\n\nc\nd"), "c\nd");
  assert.equal(logTail("x\n   error: boom\n  at y"), "error: boom\n  at y", "no leading spaces on the first line");
});

test("the restart says it waits for running agents", () => {
  assert.equal(restartWaits(update({ phase: "restart", running_agents: 2 })), "Waits for 2 agents to finish their runs.");
  assert.equal(restartWaits(update({ phase: "restart", running_agents: 1 })), "Waits for 1 agent to finish its run.");
  assert.equal(restartWaits(update({ phase: "restart" })), "");
});

test("the restart line says Loft is still up while it waits for agents", () => {
  assert.match(restartLine(false, true), /^Voice is built\. Loft restarts once your agents finish/);
  assert.match(restartLine(false, false), /^Loft is restarting/);
  assert.match(restartLine(true, true), /^Loft is restarting/, "Loft is down: it really is restarting");
});
