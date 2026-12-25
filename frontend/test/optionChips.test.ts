// Run with `npm test` (Node's own test runner; Node strips the types).
import { test } from "node:test";
import assert from "node:assert/strict";
import { answerParts, chipChosen, tapChip } from "../src/lib/optionChips.ts";

const opts = ["Postgres", "SQLite", "Files, one per day"];

test("a single choice keeps only the tapped option, and tapping it again clears it", () => {
  assert.equal(tapChip("", "SQLite", "single_choice", opts), "SQLite");
  assert.equal(tapChip("SQLite", "Postgres", "single_choice", opts), "Postgres");
  assert.equal(tapChip("something I typed", "Postgres", "single_choice", opts), "Postgres", "replaces what was typed");
  assert.equal(tapChip(" Postgres ", "Postgres", "single_choice", opts), "");
});

test("a multiple choice adds and removes options in the order tapped", () => {
  let a = tapChip("", "SQLite", "multi_choice", opts);
  assert.equal(a, "SQLite");
  a = tapChip(a, "Postgres", "multi_choice", opts);
  assert.equal(a, "SQLite, Postgres");
  a = tapChip(a, "SQLite", "multi_choice", opts);
  assert.equal(a, "Postgres");
  assert.equal(tapChip(a, "Postgres", "multi_choice", opts), "");
});

test("a multiple choice keeps words typed beside the options, and an option with a comma stays whole", () => {
  assert.equal(tapChip("Postgres, but only in prod", "SQLite", "multi_choice", opts), "Postgres, but only in prod, SQLite");
  assert.equal(tapChip("Files, one per day, Postgres", "Postgres", "multi_choice", opts), "Files, one per day");
  assert.deepEqual(answerParts("Files, one per day,SQLite", opts), ["Files, one per day", "SQLite"]);
  assert.deepEqual(answerParts("  ", opts), []);
});

test("other kinds with suggested answers fill the field like a single choice", () => {
  assert.equal(tapChip("", "Yes", "yes_no", ["Yes", "No"]), "Yes");
  assert.equal(tapChip("Yes", "No", "free_text", ["Yes", "No"]), "No");
});

test("a chip shows as chosen when the answer has it", () => {
  assert.equal(chipChosen("SQLite", "SQLite", "single_choice", opts), true);
  assert.equal(chipChosen("SQLite, Postgres", "SQLite", "single_choice", opts), false);
  assert.equal(chipChosen("SQLite, Postgres", "Postgres", "multi_choice", opts), true);
  assert.equal(chipChosen("SQLite, Postgres", "Files, one per day", "multi_choice", opts), false);
  assert.equal(chipChosen("Files, one per day", "Files, one per day", "multi_choice", opts), true);
});
