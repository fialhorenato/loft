import { test } from "node:test";
import assert from "node:assert/strict";
import { JSDOM } from "jsdom";
import { permCard } from "../src/lib/pending.ts";

test("the link finds the card in the transcript, not the Inspector's copy", () => {
  const { document } = new JSDOM(`<div id="transcript"></div><aside><div id="perm-r1">inspector</div></aside>`).window;
  const transcript = document.getElementById("transcript");
  assert.equal(permCard(transcript, "#perm-r1"), null);
  transcript!.innerHTML = `<div id="perm-r1">transcript</div>`;
  assert.equal(permCard(transcript, "#perm-r1")?.textContent, "transcript");
  assert.equal(permCard(transcript, "#other"), null);
});
