// Row selection on the shared table (agent-web select.js, docs/dashboards.md rule 7), in a real page:
// a table with figures shows their subtotal, Flow's inbox applies the ticked lines, and a version's
// Board queues the ticked tasks for AI. select.test.mjs covers the arithmetic.
import assert from "node:assert/strict";
import { join } from "node:path";
import { BIG_PROJECT, FIXTURES } from "./fixtures.mjs";
import { inboxPage } from "./intake.mjs";

const box = (row) => row.locator("label.tpick > input");
const phoneThumb = async (row) => {
  const b = await row.locator("label.tpick").boundingBox();
  assert.ok(b.width >= 44 && b.height >= 44, `a card's box is a thumb wide, not ${b.width}x${b.height}`);
};

async function subtotal(page, origin, out, width) {
  await page.goto(`${origin}/#costs/spend`, { waitUntil: "load" });
  const body = page.locator("#costs-body"), rows = body.locator("tr:has(> td > .tpick)"), bar = body.locator(".tpickbar");
  await rows.first().waitFor({ state: "visible" });
  if (width === 390) await phoneThumb(rows.first());
  await box(rows.nth(0)).check();
  await box(rows.nth(2)).check();
  await bar.getByText("2 selected").waitFor();
  assert.match(await bar.innerText(), /\$6\.00/, "1.5 and 4.5 dollars");
  const at = await bar.boundingBox(), high = page.viewportSize().height;
  assert.ok(at.y >= 0 && at.y + at.height <= high + 1, "the bar is on the screen with the rows ticked");
  await page.screenshot({ path: join(out, `picks-subtotal-${width}.png`) });
  if (width === 390) await bar.locator("[data-ppage]").click(); else await body.locator("th .tpick > input").check();
  await bar.getByText("6 selected").waitFor();
  await bar.locator("[data-pclear]").click();
  await bar.waitFor({ state: "detached" });
  assert.equal(await body.locator("tr.picked").count(), 0);
}

async function triage(page, origin, out, width) {
  const note = (text) => ({ role: "note", text }), posts = [];
  const lines = [["one", "0123456789"], ["two", "abcdefabcd"], ["three", null]];
  let waiting = lines;
  await page.route("**/api/tasks/inbox*", (route) => {
    const rows = waiting.map(([text, hash]) => ({ key: text, stage: "inbox", title: note(text), detail: { from: "outbox", owner: null, profile: "", raw: `- ${text}`, text: note(text), written: text, source: "human", since: null, held: null, hash, says: null, off: false } }));
    return route.fulfill({ json: { rows, page: inboxPage(rows), projects: [], inboxes: [], errors: [], live: waiting.map(([, hash]) => hash).filter(Boolean), runner_on: true } });
  });
  await page.route("**/api/action/intake-apply", (route) => {
    posts.push(route.request().postDataJSON());
    waiting = lines.slice(2);
    return route.fulfill({ json: { action: "intake-apply", output: "filed 2" } });
  });
  await page.goto(`${origin}/#flow/inbox`, { waitUntil: "load" });
  const panel = page.locator("#q-inbox"), rows = panel.locator("tr:has(> td > .tpick)"), bar = panel.locator(".tpickbar");
  await rows.nth(2).waitFor({ state: "visible" });
  assert.equal(await box(rows.nth(2)).isDisabled(), true, "a line with no kept answer is not ticked");
  await box(rows.nth(0)).check();
  await box(rows.nth(1)).check();
  await bar.getByText("2 selected").waitFor();
  assert.equal(await panel.locator("tr.wdet").count(), 0, "a tick does not open its line");
  await page.screenshot({ path: join(out, `picks-triage-${width}.png`) });
  await bar.getByRole("button", { name: "Apply 2 approved" }).click();
  await bar.getByText("File the 2 approved lines as their kept answers say?").waitFor();
  assert.deepEqual(posts, [], "nothing goes before the Yes");
  await bar.locator("[data-abgo]").click();
  await bar.waitFor({ state: "detached" });
  assert.deepEqual(posts, [{ only: "0123456789,abcdefabcd", confirm: true }]);
}

async function wave(page, origin, out, width, shape) {
  const posts = [], sent = new Set(), had = FIXTURES["/api/board"];
  await page.route("**/api/board?*", (route) => route.fulfill({ json: shape({ ...had, rows: had.rows.map((r) => ({ ...r, type: "fix", state: sent.has(r.raw) ? "doing" : "open", state_word: sent.has(r.raw) ? "doing" : "open", actions: sent.has(r.raw) ? ["done"] : ["start", "done"] })) }) }));
  await page.route("**/api/action/board-write", (route) => {
    const b = route.request().postDataJSON();
    posts.push([b.verb, b.raw]);
    sent.add(b.raw);
    return route.fulfill({ json: { action: "board-write", output: "queued" } });
  });
  await page.goto(`${origin}/#projects/${BIG_PROJECT.profile}/${BIG_PROJECT.name}/rows?q=version%3A%3Dv0.2.0`, { waitUntil: "load" });
  const body = page.locator("#board-body"), rows = body.locator("tr:has(> td > .tpick)"), bar = body.locator(".tpickbar");
  await rows.nth(2).waitFor({ state: "visible" });
  const tint = () => rows.nth(0).locator("td[data-role=status]").evaluate((td) => getComputedStyle(td).backgroundColor), plain = await tint();
  await box(rows.nth(0)).check();
  await box(rows.nth(2)).check();
  await bar.getByText("2 selected").waitFor();
  assert.equal(await tint(), plain, "a ticked row's state keeps its own tint");
  assert.equal(await body.locator("tr.bopen").count(), 0, "a tick does not open its row");
  await page.screenshot({ path: join(out, `picks-wave-${width}.png`) });
  await bar.getByRole("button", { name: "Dispatch to AI" }).click();
  await page.getByText("Queued 2 tasks for AI in v0.2.0.").waitFor();
  await bar.waitFor({ state: "detached" });
  assert.deepEqual(posts, [["start", had.rows[0].raw], ["start", had.rows[2].raw]]);
}

export async function picksCheck(open, origin, out, shape) {
  const errors = [];
  for (const width of [390, 1280]) for (const walk of [subtotal, triage, wave]) {
    const { context, page, seen } = await open({ width, height: 900 }, width === 390);
    page.setDefaultTimeout(15000); // A failed-control guard, matching the phone harness.
    try {
      await walk(page, origin, out, width, (body) => shape(body, seen.drift));
    } catch (e) {
      await page.screenshot({ path: join(out, `picks-failed-${walk.name}-${width}.png`) });
      errors.push(`selection ${walk.name} ${width}: ${e.message}`);
    } finally { await context.close(); }
    errors.push(...seen.errors, ...seen.drift);
  }
  return errors;
}
