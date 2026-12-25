// The `segmented` controls' elastic pill (#612): where it sits, which edge trails and how it gets there.
import { test } from "node:test";
import assert from "node:assert/strict";
import { pillDelays, pillEdges, pillMode, TRAIL_MS } from "../src/lib/elasticPill.ts";

test("the pill covers the tab, measured from its clip layer", () => {
  // A clip layer at x=101, 300px wide; the tab at x=141, 60px wide.
  assert.deepEqual(pillEdges({ left: 101, width: 300 }, { left: 141, width: 60 }), { left: 40, right: 200 });
  // The last tab reaches the layer's end; fractional rects stay exact.
  assert.deepEqual(pillEdges({ left: 0.5, width: 300.5 }, { left: 241, width: 57.5 }), { left: 240.5, right: 2.5 });
});

test("going right the left edge trails by 110ms; going left the right edge does", () => {
  assert.equal(TRAIL_MS, 110);
  assert.deepEqual(pillDelays(0, 1), { left: 110, right: 0 });
  assert.deepEqual(pillDelays(2, 1), { left: 0, right: 110 });
});

test("a jump trails by the same 110ms, with 2 to 5 tabs", () => {
  assert.deepEqual(pillDelays(0, 2), { left: 110, right: 0 });
  assert.deepEqual(pillDelays(0, 4), { left: 110, right: 0 });
  assert.deepEqual(pillDelays(4, 0), { left: 0, right: 110 });
});

test("the pill stretches between tabs, fades in or out with no tab, and jumps on a resize or the first render", () => {
  assert.equal(pillMode(0, 2, false), "move");
  assert.equal(pillMode(null, 1, false), "fade");
  assert.equal(pillMode(3, null, false), "fade");
  assert.equal(pillMode(1, 1, true), "still");
  assert.equal(pillMode(null, 0, true), "still");
});
