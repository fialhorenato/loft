import { test } from "node:test";
import assert from "node:assert/strict";
import { MAC_ONLY, machine, offered, onMac, simulatorPage } from "../src/lib/platform.ts";
import { fixedShortcuts, shortcutAction } from "../src/lib/shortcuts.ts";

// What /api/info answers on each system (the rest of its features trimmed).
const mac = { platform: "macos", features: ["tasks", "reply", "simulator", "voice", "mac_access", "terminal_login", "herdr"] };
const linux = { platform: "linux", features: ["tasks", "reply"] };

// Whether the page was built on a Mac (vite.config.ts): what it goes by until /api/info names the platform.
const MAC_BUILD = true;
const OTHER_BUILD = false;
const all = (on: boolean) => Object.fromEntries(MAC_ONLY.map((f) => [f, on]));

test("on a Mac every Mac-only feature shows", () => {
  assert.deepEqual(offered(mac, MAC_BUILD), all(true));
});

test("off the Mac none of them shows", () => {
  for (const f of MAC_ONLY) assert.equal(offered(linux, OTHER_BUILD)[f], false, f);
  assert.equal(offered({ platform: "windows", features: ["tasks"] }, OTHER_BUILD).voice, false);
});

test("before /api/info answers, a Mac's page shows them all and any other page none, so nothing flashes", () => {
  assert.deepEqual(offered(null, MAC_BUILD), all(true));
  assert.deepEqual(offered(null, OTHER_BUILD), all(false));
});

test("an old backend's /api/info, with no platform, offers everything on a Mac", () => {
  // The new page served by the old backend during an update, until the restart.
  const old = { projects_dir: "/x", version: "1.0.0" };
  assert.deepEqual(offered(old, MAC_BUILD), all(true));
  assert.deepEqual(offered({}, MAC_BUILD), all(true));
  assert.equal(onMac(old, MAC_BUILD), true);
  // A Linux page never shows them, not even from an old backend.
  assert.deepEqual(offered(old, OTHER_BUILD), all(false));
});

test("once /api/info names the platform, it wins over the build", () => {
  assert.deepEqual(offered(linux, MAC_BUILD), all(false));
  assert.deepEqual(offered(mac, OTHER_BUILD), all(true));
  assert.equal(onMac(linux, MAC_BUILD), false);
  assert.equal(onMac(mac, OTHER_BUILD), true);
});

test("each feature is read on its own", () => {
  const o = offered({ platform: "macos", features: ["voice"] }, MAC_BUILD);
  assert.equal(o.voice, true);
  assert.equal(o.simulator, false);
});

test("a link straight to /simulator shows it on a Mac and a Mac-only note elsewhere", () => {
  assert.equal(simulatorPage(null, MAC_BUILD), "show");
  assert.equal(simulatorPage(mac, MAC_BUILD), "show");
  assert.equal(simulatorPage({ version: "1.0.0" }, MAC_BUILD), "show");
  // Off the Mac: nothing until the server answers, then the note, never the Simulator.
  assert.equal(simulatorPage(null, OTHER_BUILD), "wait");
  assert.equal(simulatorPage(linux, OTHER_BUILD), "mac_only");
  assert.equal(simulatorPage({ platform: "windows", features: [] }, OTHER_BUILD), "mac_only");
  // A Mac whose server says otherwise follows the server.
  assert.equal(simulatorPage(linux, MAC_BUILD), "mac_only");
});

test("the machine is \"this Mac\" only on a Mac", () => {
  assert.equal(machine(onMac(mac, OTHER_BUILD)), "Mac");
  assert.equal(machine(onMac(linux, MAC_BUILD)), "computer");
  assert.equal(machine(onMac({ platform: "windows" }, OTHER_BUILD)), "computer");
  assert.equal(machine(onMac(null, OTHER_BUILD)), "computer");
});

const combos = { switcher: "Mod+K", next: "Mod+J" };
const key = (k: string) => ({ key: k, code: `Key${k.toUpperCase()}`, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false });

test("g m goes to the Simulator only where the server offers it", () => {
  const on = offered(mac, MAC_BUILD).simulator;
  const off = offered(linux, OTHER_BUILD).simulator;
  assert.deepEqual(shortcutAction(key("m"), { combos, typing: false, afterG: true, simulator: on }), { type: "go", path: "/simulator" });
  assert.equal(shortcutAction(key("m"), { combos, typing: false, afterG: true, simulator: off }), null);
  assert.deepEqual(shortcutAction(key("r"), { combos, typing: false, afterG: true, simulator: off }), { type: "go", path: "/repos" });
});

test("the shortcut list names the Simulator only where it's offered", () => {
  assert.ok(fixedShortcuts(offered(mac, MAC_BUILD)).some((s) => s.label === "Go to Simulator"));
  assert.ok(!fixedShortcuts(offered(linux, OTHER_BUILD)).some((s) => s.label === "Go to Simulator"));
  assert.ok(fixedShortcuts(offered(linux, OTHER_BUILD)).some((s) => s.label === "Go to Settings"));
});

test("the build tells the page whether it was built on a Mac", async () => {
  const { readFile } = await import("node:fs/promises");
  const config = await readFile(new URL("../vite.config.ts", import.meta.url), "utf8");
  assert.match(config, /__LOFT_BUILT_ON_MAC__: JSON\.stringify\(process\.platform === "darwin"\)/);
});
