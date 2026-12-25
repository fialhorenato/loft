// The Issues toolbar in one row (#1029), in jsdom against a fake API: the Filter and View menus hold every option,
// they change the URL as before, and a menu with something set says so on its button.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "localStorage", "matchMedia", "getComputedStyle"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} unobserve() {} disconnect() {} } });

const agent = { id: "a1", name: "Loft Dev", project: "loft", group: "loft", role: "dev", avatar: { svg: "<svg/>" }, status: "idle", status_text: "", running: false, interval_minutes: 0 };
globalThis.fetch = (async (url: string) => {
  const body = /\/api\/agents$/.test(url) ? [agent] : /\/api\/(issues|repos|deliveries\/summary)$/.test(url) ? [] : {};
  return new Response(JSON.stringify(body), { status: 200 });
}) as typeof fetch;

let vite: ViteDevServer;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
});
after(() => { vite.close(); dom.window.close(); });

/** The Issues page at `url`; `where()` is the URL it shows now. */
async function page(url: string) {
  const { createRoot } = await import("react-dom/client");
  const { MemoryRouter, Routes, Route, useLocation } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { default: TasksPage } = await vite.ssrLoadModule("/src/pages/Tasks.tsx");
  let loc = "";
  const Where = () => ((loc = useLocation().search), null);
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  await act(async () => root.render(h(MemoryRouter, { initialEntries: [url] }, h(Routes, null, h(Route, { path: "/issues", element: h("div", null, h(TasksPage), h(Where)) })))));
  await act(() => new Promise((r) => setTimeout(r, 100)));
  return { div, where: () => new URLSearchParams(loc), done: () => (act(() => root.unmount()), div.remove()) };
}

const button = (div: Element, name: RegExp) => [...div.querySelectorAll("button")].find((b) => name.test(b.getAttribute("aria-label") ?? b.textContent ?? ""))!;
const click = (el: Element) => act(async () => el.dispatchEvent(new window.MouseEvent("click", { bubbles: true })));
const pick = (sel: HTMLSelectElement, value: string) => act(async () => { sel.value = value; sel.dispatchEvent(new window.Event("change", { bubbles: true })); });
const sw = (div: Element, label: string) => [...div.querySelectorAll<HTMLElement>("[role=switch]")].find((s) => document.getElementById(s.getAttribute("aria-labelledby")!)?.textContent === label)!;

test("one row: kind, stages and Needs you stay out; the filters and view options sit in two menus, closed", async () => {
  const { div, done } = await page("/issues");
  try {
    assert.ok(div.querySelector("[role=group][aria-label=Show]"));
    assert.ok(div.querySelector("[role=group][aria-label='Spec state']"));
    assert.ok(button(div, /^Needs you$/));
    assert.equal(button(div, /^Filter/).getAttribute("aria-label"), "Filter");
    assert.equal(button(div, /^View/).getAttribute("aria-label"), "View");
    // No filter or view control shows until its menu opens.
    for (const l of ["Source", "Group", "Project", "Agent", "Sort"]) assert.equal(div.querySelector(`select[aria-label=${l}]`), null, l);
    assert.equal(div.querySelector("[role=switch]"), null);
  } finally { done(); }
});

test("the Filter menu holds Source, Group, Project, Agent and Created by me, and they set the URL as before", async () => {
  const { div, where, done } = await page("/issues");
  try {
    await click(button(div, /^Filter/));
    const menu = div.querySelector("[role=dialog][aria-label=Filter]")!;
    assert.ok(menu);
    await pick(menu.querySelector("select[aria-label=Source]")!, "github");
    assert.equal(where().get("source"), "github");
    await pick(menu.querySelector("select[aria-label=Agent]")!, "a1");
    assert.equal(where().get("agent"), "a1");
    assert.ok(menu.querySelector("select[aria-label=Group]") && menu.querySelector("select[aria-label=Project]"));
    await click(sw(menu, "Created by me"));
    assert.equal(where().get("mine"), "1");
    // Three set: the button says so.
    assert.equal(button(div, /^Filter/).getAttribute("aria-label"), "Filter, 3 set");
    assert.match(button(div, /^Filter/).textContent!, /Filter\s*3/);
  } finally { done(); }
});

test("the View menu holds the five toggles and Sort; a set option shows on its button, and Escape closes it", async () => {
  const { div, where, done } = await page("/issues?dense=1");
  try {
    assert.equal(button(div, /^View/).getAttribute("aria-label"), "View, 1 set");
    assert.equal(button(div, /^Filter/).getAttribute("aria-label"), "Filter");
    await click(button(div, /^View/));
    const menu = div.querySelector("[role=dialog][aria-label=View]")!;
    assert.equal(sw(menu, "Compact").getAttribute("aria-checked"), "true");
    const flags: [string, string, string][] = [["Show closed", "closed", "1"], ["Show dropped", "dropped", "1"], ["Hide shipped", "shipped", "0"], ["Group by project", "by", "project"]];
    for (const [label, key, value] of flags) {
      await click(sw(menu, label));
      assert.equal(where().get(key), value, label);
    }
    await pick(menu.querySelector("select[aria-label=Sort]")!, "progress");
    assert.equal(where().get("sort"), "progress");
    assert.equal(button(div, /^View/).getAttribute("aria-label"), "View, 6 set");
    // Turning one off takes it out of the URL and the count.
    await click(sw(menu, "Compact"));
    assert.equal(where().get("dense"), null);
    assert.equal(button(div, /^View/).getAttribute("aria-label"), "View, 5 set");
    await act(async () => document.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape" })));
    assert.equal(div.querySelector("[role=dialog]"), null);
  } finally { done(); }
});

test("a click outside closes a menu", async () => {
  const { div, done } = await page("/issues");
  try {
    await click(button(div, /^View/));
    assert.ok(div.querySelector("[role=dialog]"));
    await act(async () => document.body.dispatchEvent(new window.MouseEvent("mousedown", { bubbles: true })));
    assert.equal(div.querySelector("[role=dialog]"), null);
  } finally { done(); }
});

test("on a short screen the panel stops at the bottom and scrolls", async () => {
  const { div, done } = await page("/issues");
  const rect = window.HTMLElement.prototype.getBoundingClientRect;
  const height = window.innerHeight;
  try {
    // An iPhone SE: 568 tall, the View button's bottom at 388.
    window.HTMLElement.prototype.getBoundingClientRect = () => ({ top: 360, bottom: 388, left: 0, right: 0, width: 0, height: 28, x: 0, y: 360, toJSON() {} });
    Object.defineProperty(window, "innerHeight", { value: 568, configurable: true });
    await click(button(div, /^View/));
    const menu = div.querySelector<HTMLElement>("[role=dialog][aria-label=View]")!;
    assert.equal(menu.style.maxHeight, "156px");
    assert.match(menu.className, /overflow-y-auto/);
  } finally {
    window.HTMLElement.prototype.getBoundingClientRect = rect;
    Object.defineProperty(window, "innerHeight", { value: height, configurable: true });
    done();
  }
});

test("Escape inside a menu hands focus back to its button", async () => {
  const { div, done } = await page("/issues");
  try {
    await click(button(div, /^Filter/));
    const sel = div.querySelector<HTMLSelectElement>("[role=dialog] select[aria-label=Source]")!;
    sel.focus();
    await act(async () => sel.dispatchEvent(new window.KeyboardEvent("keydown", { key: "Escape", bubbles: true })));
    assert.equal(div.querySelector("[role=dialog]"), null);
    assert.equal(document.activeElement, button(div, /^Filter/));
  } finally { done(); }
});

test("Show closed and Show dropped keep their explanations", async () => {
  const { div, done } = await page("/issues");
  try {
    await click(button(div, /^View/));
    const menu = div.querySelector("[role=dialog][aria-label=View]")!;
    assert.equal(sw(menu, "Show closed").closest("[title]")?.getAttribute("title"), "Closed issues in the Issues column");
    assert.equal(sw(menu, "Show dropped").closest("[title]")?.getAttribute("title"), "Specs closed as not planned");
  } finally { done(); }
});
