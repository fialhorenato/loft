// Settings as six pages (#1027), in jsdom with `api` stubbed: the routes (old links included), every card on exactly
// one page, General's toggles (Show Simulator only where the server offers it, Hand-offs only in an org), the
// readings' Bar/Menu setting, and a change kept while another page is open.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";
import { act, createElement as h } from "react";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/settings", pretendToBeVisual: true });
Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
for (const k of ["HTMLElement", "Node", "Event", "MouseEvent", "KeyboardEvent", "CustomEvent", "localStorage", "matchMedia", "requestAnimationFrame", "cancelAnimationFrame"]) Object.assign(globalThis, { [k]: (dom.window as any)[k] });
Object.assign(globalThis, { EventSource: class { addEventListener() {} removeEventListener() {} close() {} }, ResizeObserver: class { observe() {} disconnect() {} }, IntersectionObserver: class { observe() {} disconnect() {} } });
// Only /api/info goes out: which Mac-only features the server offers is up to the test.
let features: string[] = [];
let older_build: object | null = null;
globalThis.fetch = (async () => new Response(JSON.stringify({ platform: "macos", features, older_build }), { status: 200 })) as typeof fetch;

let vite: ViteDevServer;
let api: any;
let createRoot: typeof import("react-dom/client").createRoot;
const view = (settings: object = {}) => ({ settings: { projects_dir: "~/dev", claude_bin: "claude", ssh_host: "", auto_update: true, messaging_rules: false, show_simulator: false, ...settings }, github_token_set: false, restart_fields: [], pending_restart: [], running_agents: 0 });
before(async () => {
  ({ createRoot } = await import("react-dom/client"));
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ api } = await vite.ssrLoadModule("/src/lib/api.ts"));
  // Every other request waits forever: only the settings, the org and /api/info answer.
  for (const k of Object.keys(api)) if (typeof api[k] === "function" && k !== "info") api[k] = () => new Promise(() => {});
  api.settings = async () => view();
  api.org = async () => ({ on: false });
});
after(() => vite.close());

const flush = () => act(async () => new Promise((r) => setTimeout(r, 10)));

/** Settings' routes as App has them, with Clean up a marker; `#where` shows the path, query and hash. */
async function render(at: string) {
  const { MemoryRouter, Routes, Route, Link, useLocation } = await vite.ssrLoadModule("/test/withRouter.ts");
  const { default: SettingsPage, OldSettings } = await vite.ssrLoadModule("/src/pages/Settings.tsx");
  const Where = () => {
    const l = useLocation();
    return h("output", { id: "where" }, `${l.pathname}${l.search}${l.hash}`);
  };
  const clean = h("main", { id: "clean" });
  const div = document.body.appendChild(document.createElement("div"));
  const root = createRoot(div);
  await act(async () =>
    root.render(
      h(MemoryRouter, { initialEntries: [at] },
        h(Where),
        h(Link, { id: "to-accounts", to: "/settings/accounts" }, "accounts"),
        h(Link, { id: "to-general", to: "/settings/general" }, "general"),
        h(Link, { id: "to-push", to: "/settings/devices#push" }, "push"),
        h(Routes, null,
          h(Route, { path: "/settings", element: h(OldSettings) }),
          h(Route, { path: "/settings/:page", element: h(SettingsPage) }),
          h(Route, { path: "/settings/clean", element: clean }),
          h(Route, { path: "/settings/mac/clean", element: clean }))),
    ),
  );
  await flush();
  return { div, where: () => div.querySelector("#where")!.textContent, unmount: () => act(() => root.unmount()) };
}
const cards = (div: Element) => [...div.querySelectorAll("section[aria-labelledby=settings-page] section[id]")].map((s) => s.id);
const lit = (div: Element) => div.querySelector("nav[aria-label=Settings] a[aria-current=page]")?.textContent;
const switches = (div: Element) => [...div.querySelectorAll("[role=switch]")].map((s) => document.getElementById(s.getAttribute("aria-labelledby")!)!.textContent);

test("/settings opens General, an old #card link the page holding it, and the clean-up links Clean up", async () => {
  for (const [at, to, page] of [
    ["/settings", "/settings/general", "General"],
    ["/settings#push", "/settings/devices#push", "Other devices"],
    ["/settings#github", "/settings/accounts#github", "Accounts"],
    ["/settings#preferences", "/settings/general#preferences", "General"],
    ["/settings?log=sweep#workspaces", "/settings/mac?log=sweep#workspaces", "This Mac"],
    ["/settings/nowhere", "/settings/general", "General"],
    ["/settings/shortcuts", "/settings/shortcuts", "Shortcuts"],
  ]) {
    const { div, where, unmount } = await render(at);
    assert.equal(where(), to, at);
    assert.equal(lit(div), page, at);
    assert.equal(div.querySelector("#settings-page")!.textContent, page, at);
    unmount();
  }
  for (const at of ["/settings/clean?agent=a1", "/settings/mac/clean"]) {
    const { div, where, unmount } = await render(at);
    assert.ok(div.querySelector("#clean"), at);
    assert.equal(where(), at);
    unmount();
  }
});

test("every card of the old page is on exactly one of the six pages, in the list's order, Elsewhere under the list", async () => {
  const { reloadInfo } = await vite.ssrLoadModule("/src/hooks/useOffered.ts");
  const { refreshOrg } = await vite.ssrLoadModule("/src/lib/org.ts");
  features = ["simulator", "voice", "mac_access", "herdr"];
  await act(async () => void (await reloadInfo()));
  api.org = async () => ({ on: true, me: "m", owner: true, members: [], auto_approve: "low", handoffs: [] });
  await act(async () => refreshOrg());
  api.herdrStatus = async () => ({ installed: true, linked: false });
  const seen: Record<string, string[]> = {};
  const pages = ["general", "updates", "accounts", "mac", "devices", "shortcuts"];
  for (const p of pages) {
    const { div, unmount } = await render(`/settings/${p}`);
    seen[p] = cards(div);
    // The page's title is its h2; each card's title is an h3 under it.
    const heads = [...div.querySelectorAll("section[aria-labelledby=settings-page] section[id]")].map((c) => c.querySelector("h2, h3")?.tagName);
    assert.ok(heads.length && heads.every((h) => h === "H3"), `${p}: ${heads}`);
    if (p === "devices") {
      // Herdr UI's two ways to set it up are parts of its card, a level under its title.
      await act(async () => [...div.querySelectorAll("#herdr button")].find((b) => b.textContent === "Set up Herdr UI")!.click());
      const herdr = [...div.querySelectorAll("#herdr :is(h2, h3, h4)")].map((h) => `${h.tagName} ${h.textContent}`);
      assert.deepEqual(herdr, ["H3 Herdr UI", "H4 On this machine", "H4 On another machine"]);
    }
    if (p === "general") {
      assert.deepEqual([...div.querySelectorAll("nav[aria-label=Settings] a")].map((a) => [a.textContent, a.getAttribute("href")]), [
        ["General", "/settings/general"], ["Updates & backups", "/settings/updates"], ["Accounts", "/settings/accounts"],
        ["This Mac", "/settings/mac"], ["Other devices", "/settings/devices"], ["Shortcuts", "/settings/shortcuts"],
        ["Project settingsOn each Project page", "/projects"], ["Agent settingsIn each agent's side panel", "/agents"],
      ]);
    }
    unmount();
  }
  assert.deepEqual(seen, {
    general: ["general", "agents", "handoffs", "top-bar"],
    updates: ["updates", "backups"],
    accounts: ["claude-login", "github", "spend"],
    mac: ["workspaces", "voice", "mac-access"],
    devices: ["https", "push", "herdr"],
    shortcuts: ["shortcuts"],
  });
  // The old page's 14 cards: Preferences' settings now sit in General's Agents and Top bar and in Updates.
  const old = ["general", "preferences", "backups", "handoffs", "workspaces", "github", "spend", "shortcuts", "herdr", "push", "https", "voice", "claude-login", "mac-access"];
  const all = Object.values(seen).flat();
  assert.equal(new Set(all).size, all.length, "no card on two pages");
  assert.deepEqual(old.filter((id) => id !== "preferences" && !all.includes(id)), []);
  const { div, unmount } = await render("/settings/accounts");
  assert.ok(div.querySelector("#github input[type=password]"), "the GitHub token is on Accounts, in the GitHub card");
  unmount();
  features = [];
  await act(async () => void (await reloadInfo()));
  api.org = async () => ({ on: false });
  api.herdrStatus = () => new Promise(() => {});
  await act(async () => refreshOrg());
});

test("General's toggles, Show Simulator only where the server offers it; Updates has auto-update; no Hand-offs outside an org", async () => {
  const { reloadInfo } = await vite.ssrLoadModule("/src/hooks/useOffered.ts");
  let { div, unmount } = await render("/settings/general");
  assert.deepEqual(switches(div), ["Messaging rules for agents", "Lead starts and resumes Deliveries"]);
  assert.ok(!cards(div).includes("handoffs"));
  unmount();

  features = ["simulator"];
  await act(async () => void (await reloadInfo()));
  ({ div, unmount } = await render("/settings/general"));
  assert.deepEqual(switches(div), ["Messaging rules for agents", "Lead starts and resumes Deliveries", "Show Simulator"]);
  unmount();

  ({ div, unmount } = await render("/settings/updates"));
  assert.deepEqual(switches(div), ["Install updates automatically"]);
  assert.equal(div.querySelector("#updates [role=switch]")!.getAttribute("aria-checked"), "true");
  unmount();
  features = [];
  await act(async () => void (await reloadInfo()));
});

test("an older build's notice is on Updates & backups, above auto-update (#740)", async () => {
  const { reloadInfo } = await vite.ssrLoadModule("/src/hooks/useOffered.ts");
  older_build = { running: "abc1234", head: "def5678", error: "error: could not compile `loft`", fix: "Fix the build, then start Loft again with ./start.sh.", since: "2026-12-09T08:00:00Z" };
  try {
    await act(async () => void (await reloadInfo()));
    let { div, unmount } = await render("/settings/updates");
    const notice = div.querySelector("#updates [role=alert]")!;
    assert.match(notice.textContent!, /^Loft is running an older build: the last build failedIt runs abc1234; the checkout is at def5678\./);
    assert.ok(notice.compareDocumentPosition(div.querySelector("#updates [role=switch]")!) & dom.window.Node.DOCUMENT_POSITION_FOLLOWING, "above auto-update");
    unmount();
    ({ div, unmount } = await render("/settings/general"));
    assert.equal(div.querySelector("[role=alert]"), null, "only on Updates & backups");
    unmount();
  } finally {
    older_build = null;
    await act(async () => void (await reloadInfo()));
  }
});

test("the readings' Bar/Menu control starts on Menu, and a change is kept on another page and saved from there", async () => {
  const sent: any[] = [];
  api.saveSettings = async (s: any) => (sent.push(s), { ...view(s), settings: { ...s, github_token: "" } });
  const { div, unmount } = await render("/settings/general");
  const group = () => div.querySelector("#top-bar [role=group][aria-labelledby=readings-label]")!;
  const pressed = () => [...group().querySelectorAll("button[aria-pressed=true]")].map((b) => b.textContent);
  assert.equal(document.getElementById("readings-label")!.textContent, "Session, week, RAM and temperature");
  assert.deepEqual(pressed(), ["Menu"], "Menu by default, as the server leaves it out");
  await act(async () => [...group().querySelectorAll("button")].find((b) => b.textContent === "Bar")!.click());
  assert.deepEqual(pressed(), ["Bar"]);
  await act(async () => (div.querySelector("#to-accounts") as HTMLElement).click());
  await flush();
  assert.equal(div.querySelector("#settings-page")!.textContent, "Accounts");
  const save = [...div.querySelectorAll("button")].find((b) => b.textContent === "Save");
  assert.ok(save, "the unsaved change is still there");
  await act(async () => save!.click());
  await flush();
  assert.equal(sent.at(-1).readings_in_bar, true);
  await act(async () => (div.querySelector("#to-general") as HTMLElement).click());
  assert.deepEqual(pressed(), ["Bar"]);
  unmount();
});

/** jsdom has no layout, so `scrollTop` is always 0: a writable one on the page's scroller stands in for the browser's. */
function scrolled(el: HTMLElement, top: number) {
  Object.defineProperty(el, "scrollTop", { value: top, writable: true, configurable: true });
}

test("another page opens at its top, unless a #card link names the card to scroll to", async () => {
  const { div, unmount } = await render("/settings/general");
  const scroller = div.querySelector<HTMLElement>(".overflow-y-auto")!;
  scrolled(scroller, 400);
  await act(async () => (div.querySelector("#to-accounts") as HTMLElement).click());
  await flush();
  assert.equal(div.querySelector("#settings-page")!.textContent, "Accounts");
  assert.equal(scroller.scrollTop, 0, "the new page opens at its top");
  scrolled(scroller, 400);
  await act(async () => (div.querySelector("#to-push") as HTMLElement).click());
  await flush();
  assert.equal(div.querySelector("#settings-page")!.textContent, "Other devices");
  assert.equal(scroller.scrollTop, 400, "a #card link leaves the scroll to the card");
  unmount();
});
