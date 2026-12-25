// Run with `pnpm test`. Every Copy button says "Copied" for 1.5 s, then goes back to its label.
import { test, mock } from "node:test";
import assert from "node:assert/strict";

test("a copy says Copied, then resets after 1.5 s; a refused clipboard says nothing", async () => {
  const { JSDOM } = await import("jsdom");
  const dom = new JSDOM("<!doctype html><body></body>", { url: "http://localhost/" });
  const copied: string[] = [];
  let refuse = false;
  Object.defineProperty(globalThis.navigator, "clipboard", { configurable: true, value: { writeText: async (t: string) => { if (refuse) throw new Error("denied"); copied.push(t); } } });
  Object.assign(globalThis, { window: dom.window, document: dom.window.document, IS_REACT_ACT_ENVIRONMENT: true });
  mock.timers.enable({ apis: ["setTimeout"] });
  const { act, createElement } = await import("react");
  const { createRoot } = await import("react-dom/client");
  const { useCopied } = await import("../src/lib/useCopied.ts");

  let shown: ReturnType<typeof useCopied> | undefined;
  const Button = () => ((shown = useCopied()), null);
  const root = createRoot(document.body.appendChild(document.createElement("div")));
  await act(async () => root.render(createElement(Button)));
  await act(async () => shown![1]("rm -rf x"));
  assert.deepEqual(copied, ["rm -rf x"]);
  assert.equal(shown![0], true);
  await act(async () => mock.timers.tick(1499));
  assert.equal(shown![0], true);
  await act(async () => mock.timers.tick(1));
  assert.equal(shown![0], false);

  refuse = true;
  await act(async () => assert.rejects(shown![1]("y")));
  assert.equal(shown![0], false);
  mock.timers.reset();
  await act(async () => root.unmount());
});
