// A Lead's LoftFlow proposal in Needs you (#993): its reason, Now and Proposed side by side, the warn line when the
// user changed the flow since, and Approve or Reject (in jsdom, `api` stubbed): a toast and the item slides out, or
// the item stays and says why.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";
import type { FlowStep } from "../src/lib/loftflow.ts";
import type { NeedsYouItem } from "../src/lib/needsYou.ts";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/needs-you", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

const build: FlowStep = { kind: "build", roles: [{ role: "dev" }], on: true };
const review: FlowStep = { kind: "final_review", roles: [{ role: "code_reviewer" }], on: true };
const NOW: FlowStep[] = [{ kind: "design", roles: [{ role: "designer", label: "ui" }], on: false }, build, { kind: "check", roles: [{ role: "qa" }, { role: "security" }, { role: "designer", label: "ui" }], on: true }, review];
const PROPOSED: FlowStep[] = [build, { kind: "check", roles: [{ role: "security" }], on: true }, { kind: "check", roles: [{ role: "qa" }], on: true }, review];
const ROLES = [
  { role: "dev", label: "Dev", agent: { id: "d", ids: ["d"], name: "Forge", avatar: { svg: "<svg/>" } } },
  { role: "qa", label: "QA", agent: null },
  { role: "security", label: "Security", agent: null },
  { role: "designer", label: "Designer", agent: null },
  { role: "code_reviewer", label: "Code reviewer", agent: null },
];
const path = "/api/projects/loftflow/proposals/7";
const item = (stale = false): NeedsYouItem => ({
  id: "loftflow:7", type: "loftflow", urgency: 2, agent: { id: "l", name: "Lead" }, task_id: null, title: "Run Security before QA",
  reason: "Security fails often.", text: "Security fails often on secrets in config; running it first saves QA a run.",
  created_at: new Date().toISOString(), age_seconds: 0, links: [], project: "loft",
  // The server hands out only a link to this card (ADR 0009): the card decides from the proposal's id.
  actions: [{ kind: "open", label: "Review in Loft", target: { url: "/needs-you" } }],
  loftflow: { id: 7, project: "loft", now: { steps: NOW }, proposed: { steps: PROPOSED }, stale, roles: ROLES, lead_avatar: { svg: "<svg/>" } },
});

let vite: ViteDevServer;
let api: any;
let LoftFlowProposal: (p: { item: NeedsYouItem; onDone: () => void }) => ReactNode;
let Toaster: () => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ api } = await vite.ssrLoadModule("/src/lib/api.ts"));
  ({ LoftFlowProposal } = await vite.ssrLoadModule("/src/components/LoftFlowProposal.tsx"));
  ({ Toaster } = await vite.ssrLoadModule("/src/components/FloatingBar.tsx"));
});
after(() => vite.close());

function later<T>() {
  let resolve!: (v: T) => void, reject!: (e: Error) => void;
  const promise = new Promise<T>((res, rej) => ((resolve = res), (reject = rej)));
  return { promise, resolve, reject };
}
async function render(el: ReactNode) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  await act(async () => root.render(h("ul", null, el, h(Toaster))));
  return { div, unmount: () => act(() => root.unmount()) };
}
const button = (div: Element, label: string) => [...div.querySelectorAll("button")].find((b) => b.textContent!.trim() === label)!;
const click = (el: Element) => act(async () => void el.dispatchEvent(new MouseEvent("click", { bubbles: true })));
const text = (el: Element) => el.textContent!.replace(/\s+/g, " ");
const steps = (div: Element, column: string) => [...div.querySelectorAll(`section[aria-label="${column}"] li`)].map((li) => text(li));

test("the item shows the Lead, the reason, and the steps Now and Proposed; the Design step only when it runs", async () => {
  const { div, unmount } = await render(h(LoftFlowProposal, { item: item(), onDone: () => {} }));
  // The head every Needs you item has: the urgency dot, the kind tag, the title, New, and "agent · project · age".
  assert.match(text(div), /^LoftFlowRun Security before QANewLead · loft · just nowSecurity fails often on secrets in config; running it first saves QA a run\./);
  assert.equal(div.querySelector("span[title]")?.getAttribute("title"), "Needs you", "the urgency dot");
  assert.deepEqual(steps(div, "Now"), ["1BuildDev", "2CheckQASecurityDesignerui", "3Code ReviewCode reviewer"]);
  assert.deepEqual(steps(div, "Proposed"), ["1BuildDev", "2CheckSecurity", "3CheckQA", "4Code ReviewCode reviewer"]);
  assert.equal(div.querySelector("[data-loftflow-stale]"), null);
  assert.equal(div.querySelectorAll("section button").length, 0, "read-only: nothing to edit");
  await unmount();
});

test("a flow the user changed since the proposal says so above the columns", async () => {
  const { div, unmount } = await render(h(LoftFlowProposal, { item: item(true), onDone: () => {} }));
  assert.equal(text(div.querySelector("[data-loftflow-stale]")!), "You changed the LoftFlow after the Lead proposed this. Approving replaces your change with the Proposed flow.");
  await unmount();
});

test("Approve sends the approval, breathes while pending, then toasts and slides out", async () => {
  const sent: unknown[] = [];
  const answer = later<object>();
  api.decideLoftflow = (id: number, decision: string) => (sent.push([`/api/projects/loftflow/proposals/${id}`, { decision }]), answer.promise);
  let done = 0;
  const { div, unmount } = await render(h(LoftFlowProposal, { item: item(), onDone: () => done++ }));
  await click(button(div, "Approve"));
  assert.deepEqual(sent, [[path, { decision: "approve" }]]);
  assert.match(button(div, "Approve").className, /animate-breathe/);
  assert.equal(button(div, "Reject").disabled, true);
  await act(async () => answer.resolve({}));
  assert.match(text(document.body), /LoftFlow updated/);
  assert.match(div.querySelector('[data-needs-you="loftflow"]')!.className, /row-out/);
  await act(() => new Promise((r) => setTimeout(r, 400)));
  assert.equal(done, 1, "the list reloads after the slide");
  await unmount();
});

test("Reject toasts; a failed one keeps the item and says why", async () => {
  api.decideLoftflow = async () => {
    throw new Error("That proposal is gone: it was approved, rejected or replaced.");
  };
  const { div, unmount } = await render(h(LoftFlowProposal, { item: item(), onDone: () => {} }));
  await click(button(div, "Reject"));
  assert.match(text(div), /That proposal is gone: it was approved, rejected or replaced\./);
  assert.doesNotMatch(div.querySelector('[data-needs-you="loftflow"]')!.className, /row-out/);
  assert.equal(button(div, "Approve").disabled, false, "it can be tried again");
  api.decideLoftflow = async () => ({});
  await click(button(div, "Reject"));
  assert.match(text(document.body), /Proposal rejected/);
  await unmount();
});
