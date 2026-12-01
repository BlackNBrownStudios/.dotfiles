// The page's number formatters (.local/src/agent-web/static/ui.js: usd, kfmt, dur, secs, ageMin) read
// as agent_core::fmt does. fmt-vectors.json is the one reading: agent-core's fmt.rs test checks it
// in Rust, this checks it in the page, so the two cannot differ. Run by `node --test` from
// tests/unit/agent_web_queue.bats.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);
const vectors = JSON.parse(readFileSync(new URL("../../agent-core/fmt-vectors.json", dir), "utf8"));
const ctx = vm.createContext({ document: { addEventListener() {} }, console });
vm.runInContext(readFileSync(new URL("../../web-kit/kb-ui.js", dir), "utf8") + ";this.kbUi = kbUi;", ctx);
vm.runInContext(readFileSync(new URL("ui.js", dir), "utf8") + ";this.f = { usd, kfmt, dur, secs, ageMin, durSecs };", ctx, { filename: "ui.js" });
const { usd, kfmt, dur, ageMin, durSecs } = ctx.f;

// The vector table name -> the page formatter that must read it the same.
const PAGE = { usd, tokens: kfmt, dur_secs: durSecs, dur_min: dur, age_min: ageMin };

test("every formatter fmt-vectors.json names reads in the page as agent_core::fmt reads it", () => {
  assert.deepEqual(Object.keys(vectors).sort(), Object.keys(PAGE).sort(), "a vector table without a page formatter, or the reverse");
  for (const [name, rows] of Object.entries(vectors)) {
    for (const [input, want] of rows) assert.equal(PAGE[name](input), want, `${name}(${input})`);
  }
});

test("a missing figure reads - on the page, never $0 or 0m", () => {
  assert.equal(usd(null), "-");
  assert.equal(kfmt(null), "-");
  assert.equal(dur(null), "-");
  assert.equal(ctx.f.secs(0), "-");
  assert.equal(ctx.f.secs(null), "-");
});
