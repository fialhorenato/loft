// Run with `npm test` (Node's own test runner; Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { optionPreview, previewItems, stepPreview } from "../src/lib/previews.ts";

test("the viewer shows the question's preview first, then each option's that has one", () => {
  const q = { preview: "home.png", options: ["A", "B", "C"], option_previews: ["a.jpg", null, "c.webp"] };
  assert.deepEqual(previewItems(q), [
    { file: "home.png", option: null },
    { file: "a.jpg", option: "A" },
    { file: "c.webp", option: "C" },
  ]);
  assert.deepEqual(previewItems({ options: ["A"], option_previews: ["a.jpg"] }), [{ file: "a.jpg", option: "A" }], "options only");
});

test("text options and questions from older Loft versions have no previews", () => {
  const q = { options: ["A", "B"] };
  assert.equal(optionPreview(q, 0), null);
  assert.deepEqual(previewItems(q), []);
  assert.deepEqual(previewItems({ preview: null }), []);
  assert.equal(optionPreview({ options: ["A", "B"], option_previews: ["a.png"] }, 1), null, "a shorter list leaves the rest without");
});

test("flipping through previews wraps around both ways", () => {
  assert.equal(stepPreview(0, 1, 3), 1);
  assert.equal(stepPreview(2, 1, 3), 0);
  assert.equal(stepPreview(0, -1, 3), 2);
  assert.equal(stepPreview(0, 1, 1), 0);
  assert.equal(stepPreview(0, 1, 0), 0);
});
