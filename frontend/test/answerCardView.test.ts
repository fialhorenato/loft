// The answer card in jsdom: only the options scroll, so Reply… stays in view below a long list.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let AnswerCard: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ AnswerCard } = await vite.ssrLoadModule("/src/pages/agents/AnswerCard.tsx"));
});
after(() => vite.close());

function render(answers: string[]) {
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  const card = { question: "Which one?", answers };
  act(() => root.render(h(AnswerCard as any, { card, agentName: "Dev", busy: false, onAnswer: () => {}, onReply: () => {} })));
  const reply = [...div.querySelectorAll("button")].find((b) => b.textContent!.includes("Reply…"))!;
  return { div, reply, unmount: () => act(() => root.unmount()) };
}

test("only the options scroll; Reply… is outside the scroll box", () => {
  const { div, reply, unmount } = render(["Option one, a long one", "Option two", "Option three"]);
  const box = div.querySelector(".overflow-y-auto")!;
  assert.match(box.className, /max-h-\[40dvh\]/);
  assert.equal(box.querySelectorAll("button").length, 3, "the options");
  assert.ok(!box.contains(reply), "Reply… never scrolls out of view");
  assert.equal(reply.parentElement, box.parentElement, "Reply… is the last item of the outer wrapping row");
  assert.equal(reply.parentElement!.lastElementChild, reply);
  unmount();
});

test("with no options, the row holds Reply… alone", () => {
  const { div, reply, unmount } = render([]);
  assert.equal(div.querySelector(".overflow-y-auto"), null);
  assert.equal(reply.parentElement!.children.length, 1);
  unmount();
});
