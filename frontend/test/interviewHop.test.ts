// The interview modal's Hops in jsdom: focusing one passes focus on to the answer field after (footer) or before
// (header) the one just left, and with no answer fields it lets go of focus.
import { after, afterEach, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h, useRef, type ReactNode } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "FocusEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let Hop: (p: object) => ReactNode;
let createRoot: typeof import("react-dom/client").createRoot;
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ Hop } = await vite.ssrLoadModule("/src/pages/agents/InterviewView.tsx"));
});
const mounted: (() => void)[] = [];
afterEach(() => mounted.splice(0).forEach((u) => u()));
after(() => vite.close());

// The modal's shape: header Hop, the fields box, footer Hop.
function Modal({ n }: { n: number }) {
  const fields = useRef<HTMLDivElement>(null);
  return h("div", null,
    h(Hop, { step: -1, fields }),
    h("div", { ref: fields }, ...Array.from({ length: n }, (_, i) => h("textarea", { key: i, id: `a${i}` }))),
    h(Hop, { step: 1, fields }));
}
// Compared by id: a failing assert on jsdom elements spends minutes printing them.
const focused = () => document.activeElement?.id || document.activeElement?.tagName;
function mount(n: number) {
  const root = createRoot(document.body.appendChild(document.createElement("div")));
  act(() => root.render(h(Modal, { n })));
  mounted.push(() => act(() => root.unmount()));
  const [header, footer] = [...document.querySelectorAll("input")];
  return { header, footer, field: (i: number) => document.getElementById(`a${i}`) as HTMLTextAreaElement };
}

test("↓ from an answer (the footer Hop) lands on the next answer", () => {
  const { footer, field } = mount(3);
  field(0).focus();
  act(() => footer.focus());
  assert.equal(focused(), "a1");
});

test("↑ from an answer (the header Hop) lands on the one before", () => {
  const { header, field } = mount(3);
  field(2).focus();
  act(() => header.focus());
  assert.equal(focused(), "a1");
});

test("with no answer fields a Hop lets go of focus", () => {
  const { footer } = mount(0);
  act(() => footer.focus());
  assert.equal(focused(), "BODY");
});
