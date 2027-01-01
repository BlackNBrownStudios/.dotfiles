// The rendered Flow controls against a stateful API fixture. CLI argv and store round trips
// are covered by action_table::intake and notes-cli::line_store tests.
import assert from "node:assert/strict";
import { join } from "node:path";

const note = (text) => ({ role: "note", text });
const summary = (columns, n) => ({ picks: { sums: [], rows: Array.from({ length: n }, (_, i) => ({ key: `line-${i}` })) }, q: "", state: "", sort: "", dir: "", total: n, shown: n, states: [{ name: "all", n }], facets: [], columns: columns.map((key, i) => ({ key, role: i === 0 ? "lead" : "", sort: "", next_sort: key, next_dir: "asc" })) });
const INBOX_COLS = ["title", "project", "owner", "since", "source", "hold", "answer"];
const DROPPED_COLS = ["text", "from", "profile", "owner", "day", "why", "by"];

export function inboxPage(rows) {
  const cols = [["title", "line"], ["project", "project"], ["source", "source"], ["since", "age"], ["hold", "why held"], ["answer", "kept answer"]]
    .map(([key, name]) => ({ key, name, num: key === "since", ...(key === "title" ? { flex: 24 } : {}) }));
  const why = note("no kept answer yet: Propose keeps one");
  const intake = [["file", "File as..."], ["dup", "Dup of..."], ["skip", "Skip: why"], ["sheet", "To sheet"]]
    .map(([key, label]) => ({ key, label, off: why }));
  intake.push({ key: "move", label: "Move to..." }, { key: "edit", label: "Edit" }, { key: "drop", label: "Drop" });
  return [{ id: "inbox", parts: [
    { kind: "ctl", ctl: "inbox-review", target: "" },
    { kind: "table", pre: "i", id: "qi", hint: "search a waiting line", view: summary(INBOX_COLS, rows.length), cols,
      rows: rows.map(({ detail }, i) => ({ cells: [
        { v: detail.text.text, ctl: { ctl: "inbox-approve", target: String(i) } },
        { v: "outbox", tone: "dim" }, { v: detail.source }, { v: "-" }, { v: "", tone: "warn" },
        { v: why.text, tone: "dim", ctl: { ctl: "inbox-actions", target: String(i), intake } },
      ] })), empty: note("Nothing waits in the outbox or a project's inbox."),
    },
  ] }];
}

async function intakeRoutes(page, shapeDropped) {
  let text = "Intake browser round trip", dropped = false;
  const posts = [];
  const raw = () => `- ${text}`;
  const stamped = () => `${raw()} <!-- dropped: stale 2026-12-20 by human -->`;
  await page.route("**/api/tasks/inbox*", (route) => {
    const detail = { from: "outbox", owner: null, profile: "", raw: raw(), text: note(text), written: text, source: "human", since: null, held: null, hash: null, says: null, off: false };
    const rows = dropped ? [] : [{ key: "browser-line", stage: "inbox", title: note(text), detail }];
    return route.fulfill({ json: { rows, page: inboxPage(rows), projects: [], inboxes: [], errors: [], live: [], runner_on: true } });
  });
  await page.route("**/api/intake/dropped*", (route) => {
    const rows = dropped ? [{ from: "outbox", owner: null, profile: "", raw: stamped(), text: note(text), why: note("stale"), day: "2026-12-20", by: "human" }] : [];
    return route.fulfill({ json: shapeDropped({ rows, errors: [], table: summary(DROPPED_COLS, rows.length) }) });
  });
  await page.route("**/api/action/outbox-*", (route) => {
    const action = new URL(route.request().url()).pathname.split("/").pop();
    const args = route.request().postDataJSON();
    assert.equal(args.target, action === "outbox-restore" ? stamped() : raw());
    assert.equal(args.confirm, true);
    posts.push(action);
    if (action === "outbox-edit") text = args.to;
    else if (action === "outbox-drop") { assert.equal(args.why, "stale"); dropped = true; }
    else if (action === "outbox-restore") dropped = false;
    else assert.fail(`unexpected action ${action}`);
    return route.fulfill({ json: { action, output: "done" } });
  });
  return posts;
}

async function roundTrip(page, origin, out, width) {
  await page.goto(`${origin}/#flow/inbox`, { waitUntil: "load" });
  const panel = page.locator("#q-inbox");
  await panel.locator('[data-t="edit"]').waitFor({ state: "visible" });
  await panel.locator('[data-t="edit"]').click();
  await panel.locator('[data-abin="to"]').fill("Edited intake browser line");
  await panel.locator("[data-abgo]").click();
  await panel.getByText("Edited intake browser line", { exact: true }).waitFor();
  await panel.locator('[data-t="drop"]').click();
  await panel.locator('[data-abin="why"]').fill("stale");
  await panel.locator("[data-abgo]").click();
  await panel.locator('[data-t="drop"]').waitFor({ state: "detached" });
  await panel.locator('[data-t="view"][data-v="dropped"]').click();
  await panel.locator('[data-t="restore"]').waitFor({ state: "visible" });
  await panel.getByText("stale", { exact: true }).waitFor();
  await page.screenshot({ path: join(out, `intake-dropped-${width}.png`) });
  await panel.locator('[data-t="restore"]').click();
  await panel.locator("[data-abgo]").click();
  await panel.locator('[data-t="restore"]').waitFor({ state: "detached" });
  await panel.locator('[data-t="view"][data-v="waiting"]').click();
  await panel.getByText("Edited intake browser line", { exact: true }).waitFor();
  await page.screenshot({ path: join(out, `intake-restored-${width}.png`) });
}

export async function intakeCheck(open, origin, out, shapeDropped) {
  const errors = [];
  for (const width of [390, 1280]) {
    const { context, page, seen } = await open({ width, height: 900 }, width === 390);
    page.setDefaultTimeout(15000); // A failed-control guard, matching the phone harness.
    try {
      const posts = await intakeRoutes(page, (body) => shapeDropped(body, seen.drift));
      await roundTrip(page, origin, out, width);
      assert.deepEqual(posts, ["outbox-edit", "outbox-drop", "outbox-restore"]);
    } catch (e) {
      await page.screenshot({ path: join(out, `intake-failed-${width}.png`) });
      errors.push(`intake ${width}: ${e.message}`);
    }
    finally { await context.close(); }
    errors.push(...seen.errors);
  }
  return errors;
}
