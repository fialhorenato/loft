// Settings: a field's label names its input, and the (?) popover is outside the label.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";

const dom = new JSDOM("<!doctype html><body></body>", { pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "FocusEvent"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });

let vite: ViteDevServer;
let SettingsField: any;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ SettingsField } = await vite.ssrLoadModule("/src/components/SettingsField.tsx"));
});
after(() => vite.close());

const click = (el: Element) => act(() => void el.dispatchEvent(new dom.window.MouseEvent("click", { bubbles: true })));

function render() {
  const host = document.body.appendChild(document.createElement("div"));
  act(() => createRoot(host).render(createElement(SettingsField, { label: "SSH host", hint: "Short.", help: "The long version." }, (id: string) => createElement("input", { id }))));
  return host;
}

test("the label names the input, and the (?) is not inside the label", () => {
  const host = render();
  const input = host.querySelector("input")!;
  const label = host.querySelector("label")!;
  assert.equal(label.htmlFor, input.id);
  assert.equal(label.textContent, "SSH host");
  assert.equal(label.querySelector("button"), null);
  assert.equal(host.querySelector("button")?.getAttribute("aria-label"), "More about SSH host");
});

test("the (?) opens its popover, linked by aria-controls, and Esc and a tap elsewhere close it", () => {
  const host = render();
  const b = host.querySelector("button")!;
  assert.equal(b.getAttribute("aria-expanded"), "false");
  click(b);
  const id = b.getAttribute("aria-controls")!;
  const pop = document.getElementById(id);
  assert.equal(pop?.textContent, "The long version.");
  assert.equal(b.getAttribute("aria-expanded"), "true");
  act(() => void document.dispatchEvent(new dom.window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
  assert.equal(document.getElementById(id), null);
  click(b);
  act(() => void document.body.dispatchEvent(new dom.window.MouseEvent("pointerdown", { bubbles: true })));
  assert.equal(b.getAttribute("aria-expanded"), "false");
});

test("the popover is drawn on the body, above the cards, and a tap on it keeps it open", () => {
  const host = render();
  const b = host.querySelector("button")!;
  click(b);
  const pop = document.getElementById(b.getAttribute("aria-controls")!)!;
  assert.equal(pop.parentElement, document.body, "not inside the card, so a later card can't cover it");
  assert.equal(host.contains(pop), false);
  assert.match(pop.className, /\bfixed\b/);
  act(() => void pop.dispatchEvent(new dom.window.MouseEvent("pointerdown", { bubbles: true })));
  assert.equal(b.getAttribute("aria-expanded"), "true");
  click(b);
});

test("the popover closes when focus leaves it", () => {
  const host = render();
  const b = host.querySelector("button")!;
  click(b);
  act(() => void b.dispatchEvent(new dom.window.FocusEvent("focusout", { bubbles: true, relatedTarget: host.querySelector("input") })));
  assert.equal(b.getAttribute("aria-expanded"), "false");
});

test("a press on the popover's text keeps it open; focus leaving the popover closes it", () => {
  const host = render();
  const b = host.querySelector("button")!;
  click(b);
  const pop = document.getElementById(b.getAttribute("aria-controls")!)!;
  // A press on the text moves focus from the (?) to the popover.
  act(() => void b.dispatchEvent(new dom.window.FocusEvent("focusout", { bubbles: true, relatedTarget: pop })));
  assert.equal(b.getAttribute("aria-expanded"), "true");
  act(() => void pop.dispatchEvent(new dom.window.FocusEvent("focusout", { bubbles: true, relatedTarget: host.querySelector("input") })));
  assert.equal(b.getAttribute("aria-expanded"), "false");
});

test("while open, the (?) is described by its popover", () => {
  const host = render();
  const b = host.querySelector("button")!;
  assert.equal(b.getAttribute("aria-describedby"), null);
  click(b);
  const id = b.getAttribute("aria-describedby");
  assert.equal(document.getElementById(id!)?.textContent, "The long version.");
  click(b);
  assert.equal(b.getAttribute("aria-describedby"), null);
});

test("the popover closes once its (?) scrolls off screen, and stays while the (?) is on screen", () => {
  const host = render();
  const b = host.querySelector("button")!;
  const at = (top: number) => (b.getBoundingClientRect = () => ({ top, bottom: top + 20, left: 100, right: 120, width: 20, height: 20, x: 100, y: top, toJSON() {} }) as DOMRect);
  at(300);
  click(b);
  const scroll = () => act(() => void document.dispatchEvent(new dom.window.Event("scroll")));
  at(-10);
  scroll();
  assert.equal(b.getAttribute("aria-expanded"), "true", "partly on screen: still open");
  at(-30);
  scroll();
  assert.equal(b.getAttribute("aria-expanded"), "false", "above the top: closed");
  at(300);
  click(b);
  at(window.innerHeight + 5);
  scroll();
  assert.equal(b.getAttribute("aria-expanded"), "false", "below the bottom: closed");
});

test("Toggle: the label and the hint both toggle the switch, and the (?) sits outside the label", async () => {
  const { Toggle } = await vite.ssrLoadModule("/src/components/Toggle.tsx");
  const host = document.body.appendChild(document.createElement("div"));
  const seen: boolean[] = [];
  const draw = (disabled = false) => act(() => createRoot(host).render(createElement(Toggle, { on: false, onChange: (v: boolean) => seen.push(v), label: "Quiet hours", hint: "No wake-ups at night.", help: "The long version.", disabled })));
  draw();
  const sw = host.querySelector("[role=switch]") as HTMLButtonElement;
  const [label, hint] = [...host.querySelectorAll("label")];
  assert.equal(label.htmlFor, sw.id);
  assert.equal(hint.htmlFor, sw.id);
  assert.equal(sw.getAttribute("aria-labelledby"), label.id, "the switch is named by the label alone");
  assert.equal(sw.getAttribute("aria-describedby"), hint.id);
  click(label);
  click(hint);
  assert.deepEqual(seen, [true, true]);
  assert.equal(host.querySelector("label button"), null);
  assert.equal(host.querySelector("button[aria-label='More about Quiet hours']")?.closest("label"), null);
});

test("Toggle: disabled while its value loads, a click does nothing", async () => {
  const { Toggle } = await vite.ssrLoadModule("/src/components/Toggle.tsx");
  const host = document.body.appendChild(document.createElement("div"));
  const seen: boolean[] = [];
  act(() => createRoot(host).render(createElement(Toggle, { on: false, onChange: (v: boolean) => seen.push(v), label: "Lead", disabled: true })));
  const sw = host.querySelector("[role=switch]") as HTMLButtonElement;
  assert.equal(sw.disabled, true);
  click(sw);
  click(host.querySelector("label")!);
  assert.deepEqual(seen, []);
});
