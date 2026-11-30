// The live event stream on a hosted loft: `rest` from the machine's proxy closes it, and the next sign of a person
// (focus here) opens it again. Vite loads events.ts as the app does; the window is jsdom's.
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { createServer, type ViteDevServer } from "vite";

const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/" });
Object.assign(globalThis, { window: dom.window, document: dom.window.document });

// Every stream opened, newest last.
const streams: FakeSource[] = [];
class FakeSource {
  onopen: (() => void) | null = null;
  onerror: (() => void) | null = null;
  onmessage: ((m: { data: string }) => void) | null = null;
  closed = false;
  url: string;
  private listeners = new Map<string, (() => void)[]>();
  constructor(url: string) {
    this.url = url;
    streams.push(this);
  }
  addEventListener(type: string, fn: () => void) {
    this.listeners.set(type, [...(this.listeners.get(type) ?? []), fn]);
  }
  removeEventListener(type: string, fn: () => void) {
    this.listeners.set(type, (this.listeners.get(type) ?? []).filter((f) => f !== fn));
  }
  close() {
    this.closed = true;
  }
  emit(type: string) {
    for (const fn of this.listeners.get(type) ?? []) fn();
  }
}
Object.assign(globalThis, { EventSource: FakeSource });

let vite: ViteDevServer;
let onConnection: (fn: (live: boolean) => void) => void;
before(async () => {
  vite = await createServer({ logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false } });
  ({ onConnection } = await vite.ssrLoadModule("/src/lib/events.ts"));
});
after(() => vite.close());

test("rest closes the stream, and focus opens a new one", () => {
  const live: boolean[] = [];
  onConnection((v) => live.push(v));
  assert.equal(streams.length, 1);
  assert.equal(streams[0].url, "/api/events");
  streams[0].onopen!();
  assert.deepEqual(live, [true]);

  streams[0].emit("rest");
  assert.equal(streams[0].closed, true, "closed, so the browser doesn't retry and keep the machine awake");
  assert.deepEqual(live, [true, false]);
  assert.equal(streams.length, 1, "nothing reopens it until someone comes back");

  dom.window.dispatchEvent(new dom.window.Event("focus"));
  assert.equal(streams.length, 2, "focus reopens it");
  assert.equal(streams[1].closed, false);
  streams[1].onopen!();
  assert.deepEqual(live, [true, false, true]);

  dom.window.dispatchEvent(new dom.window.Event("focus"));
  assert.equal(streams.length, 2, "an open stream isn't opened twice");
});
