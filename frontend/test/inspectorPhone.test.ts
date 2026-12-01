// Run with `pnpm test`. The agent inspector on a phone (#726): at 320 the working-hours days and times, and a
// memory with a long word, ran past the panel. Like composer.test, it reads the source.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const quiet = readFileSync(new URL("../src/pages/agents/QuietHours.tsx", import.meta.url), "utf8");
const inspector = readFileSync(new URL("../src/pages/agents/Inspector.tsx", import.meta.url), "utf8");

test("the seven days are a grid that keeps 32px chips where they fit and shrinks where they don't", () => {
  assert.match(quiet, /<div className="grid w-full max-w-\[248px\] grid-cols-7 gap-1">/);
  assert.doesNotMatch(quiet, /"w-8 rounded-md py-1/, "no fixed-width day chip");
});

test("the two time inputs shrink inside the card instead of running past it", () => {
  assert.match(quiet, /<div className="flex max-w-full items-center gap-1\.5">/);
  assert.equal(quiet.match(/<input type="time" className="input w-\[6\.5rem\] min-w-0 px-2 py-1"/g)?.length, 2);
});

test("a memory's title and details break long words, and its tags wrap", () => {
  assert.match(inspector, /<span className="min-w-0 break-words">\{m\.title\}<\/span>/);
  assert.match(inspector, /whitespace-pre-wrap break-words pl-5[^"]*">\{m\.content\}/);
  assert.match(inspector, /"mt-1\.5 flex flex-wrap items-center gap-2 pl-5 font-mono/);
});
