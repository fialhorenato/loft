// A ticket's or a spec's Priority: the High / Normal / Low control on its issue view, the GitHub label line, and the board's chip.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { hasPriority, priorityChip, priorityLabelLine } from "../src/lib/priority.ts";
import { ticketsOf } from "../src/lib/specViews.ts";

const dom = new JSDOM("<!doctype html><body></body>", { pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let PriorityControl: any;
let PriorityChip: any;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ PriorityControl, PriorityChip } = await vite.ssrLoadModule("/src/components/PriorityControl.tsx"));
});
after(() => vite.close());

/** A save the test answers: `ok()` or `fail(reason)`, and what it was asked. */
function saver() {
  const asked: string[] = [];
  let answer: { ok: () => void; fail: (e: Error) => void } | null = null;
  const save = (p: string) => (asked.push(p), new Promise<void>((ok, fail) => (answer = { ok, fail })));
  return { asked, save, ok: () => act(async () => answer!.ok()), fail: (why: string) => act(async () => answer!.fail(new Error(why))) };
}

function render(props: object) {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  act(() => root.render(createElement(PriorityControl, props)));
  return { host, rerender: (p: object) => act(() => root.render(createElement(PriorityControl, p))) };
}

const pressed = (host: Element) => [...host.querySelectorAll("button[aria-pressed=true]")].map((b) => b.textContent);
const button = (host: Element, text: string) => [...host.querySelectorAll("button")].find((b) => b.textContent === text)!;
const click = (el: Element) => act(() => void el.dispatchEvent(new dom.window.MouseEvent("click", { bubbles: true })));
const busy = (host: Element) => host.querySelector("[role=group]")!.getAttribute("aria-busy") === "true";
const breathes = (host: Element) => !!host.querySelector(".elastic-pill.animate-breathe");

test("it shows High / Normal / Low with the current one active, under a Priority label", () => {
  const { host } = render({ value: "normal", github: true, save: saver().save });
  assert.deepEqual([...host.querySelectorAll("button")].map((b) => b.textContent), ["High", "Normal", "Low"]);
  assert.deepEqual(pressed(host), ["Normal"]);
  const group = host.querySelector("[role=group]")!;
  assert.equal(document.getElementById(group.getAttribute("aria-labelledby")!)?.textContent, "Priority");
  assert.equal(host.querySelector(".font-mono")?.textContent, "No GitHub label");
});

test("an older Loft issue's urgent shows as High", () => {
  const { host } = render({ value: "urgent", github: true, save: saver().save });
  assert.deepEqual(pressed(host), ["High"]);
  assert.equal(host.querySelector(".font-mono")?.textContent, "GitHub label: priority:high");
});

test("a click saves at once: the choice shows and breathes until the server answers", async () => {
  const s = saver();
  const { host } = render({ value: "normal", github: true, save: s.save });
  click(button(host, "Low"));
  assert.deepEqual(s.asked, ["low"]);
  assert.deepEqual(pressed(host), ["Low"]);
  assert.equal(host.querySelector(".font-mono")?.textContent, "GitHub label: priority:low");
  assert.ok(busy(host) && breathes(host));
  // A second click while it saves is ignored.
  click(button(host, "High"));
  assert.deepEqual(s.asked, ["low"]);
  await s.ok();
  assert.ok(!busy(host) && !breathes(host));
  assert.deepEqual(pressed(host), ["Low"], "kept until the issue's new priority arrives");
});

test("clicking the current one sends nothing", () => {
  const s = saver();
  const { host } = render({ value: "high", github: true, save: s.save });
  click(button(host, "High"));
  assert.deepEqual(s.asked, []);
});

test("a failed save goes back and says why, in the error line", async () => {
  const s = saver();
  const { host } = render({ value: "high", github: true, save: s.save });
  click(button(host, "Normal"));
  await s.fail("GitHub is down.");
  assert.deepEqual(pressed(host), ["High"]);
  const err = host.querySelector(".text-bad");
  assert.equal(err?.textContent?.trim(), "Couldn't save the priority: GitHub is down.");
  // The next try clears it.
  click(button(host, "Low"));
  assert.equal(host.querySelector(".text-bad"), null);
});

test("a priority changed elsewhere shows; without GitHub there's no label line", () => {
  const { host, rerender } = render({ value: "normal", github: false, save: saver().save });
  assert.equal(host.querySelector(".font-mono"), null);
  rerender({ value: "low", github: false, save: saver().save });
  assert.deepEqual(pressed(host), ["Low"]);
});

test("only a spec or a ticket has a Priority: the labels the backend mirrors it for", () => {
  assert.equal(hasPriority(["spec"]), true);
  assert.equal(hasPriority(["Ready-For-Agent", "ui"]), true);
  assert.equal(hasPriority(["bug"]), false);
  assert.equal(hasPriority([]), false);
});

test("the label line names the GitHub label, none for Normal", () => {
  assert.deepEqual(["high", "urgent", "normal", "low"].map((p) => priorityLabelLine(p as any)), ["GitHub label: priority:high", "GitHub label: priority:high", "No GitHub label", "GitHub label: priority:low"]);
});

test("a board card's chip is neutral: ↑ High in fg-2, ↓ Low in fg-3, nothing for Normal", () => {
  assert.deepEqual(priorityChip("high"), { text: "↑ High", className: "text-fg-2" });
  assert.deepEqual(priorityChip("urgent"), { text: "↑ High", className: "text-fg-2" });
  assert.deepEqual(priorityChip("low"), { text: "↓ Low", className: "text-fg-3" });
  assert.equal(priorityChip("normal"), null);
  assert.equal(priorityChip(undefined), null);
  const host = document.body.appendChild(document.createElement("div"));
  act(() => createRoot(host).render(createElement("div", null, createElement(PriorityChip, { value: "low" }), createElement(PriorityChip, { value: "normal" }))));
  assert.equal(host.innerHTML.includes("text-warn") || host.innerHTML.includes("text-bad") || host.innerHTML.includes("text-good"), false, "no status colour");
  assert.deepEqual([...host.querySelectorAll(".chip")].map((c) => c.textContent), ["↓ Low"]);
});

test("a spec's tickets carry their Loft issue's priority to the board", () => {
  const task = (o: object) => ({ id: "x", title: "T", description: "", labels: [], status: "ready", state: "open", priority: "normal", parent_id: null, github: null, updated_at: "", ...o }) as any;
  const spec = task({ id: "s", labels: ["spec"], github: { repo: "o/r", number: 10 } });
  const kid = task({ id: "k", parent_id: "s", priority: "high" });
  assert.deepEqual(ticketsOf(spec, null, [spec, kid]).map((t) => t.priority), ["high"]);
  const own = task({ id: "o", priority: "low", github: { repo: "o/r", number: 11 } });
  const d = { tickets: [{ number: 11, title: "Own", state: "open", verdicts: {} }], waiting_for_lead: [] } as any;
  assert.deepEqual(ticketsOf(spec, d, [spec, own]).map((t) => t.priority), ["low"]);
});
