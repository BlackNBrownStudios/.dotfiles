// The filter check (table.js tblBar, the phone filter sheet): at phone width on Log, Home and Sessions the first
// record starts inside the first screen, each table's bar is one line (the search and the Filters button), each
// state chip row is one line, and no sort, facet or window is drawn in the page outside the open sheet. On Log's
// Work table the Filters button opens a full-width bottom sheet, and a sort, a facet tick and a window pick each
// change the view with the sheet still open after the redraw; Done closes it. render.mjs runs it; under --control
// it gets FILTER_CONTROL_CSS, which draws the sheet's contents in the bar again, and must report it.
export const FILTER_CONTROL_CSS = "dialog.tqsheet:not([open]), dialog.tqsheet:not([open]) > .kb-dlg-sb { display: contents !important; } " +
  "dialog.tqsheet:not([open]) > :is(.kb-dlg-h, .kb-dlg-foot) { display: none !important; }";
// The tabs whose first record the plan names (P2), with the row each one's brief measures (render.mjs TABS).
const FIRST = [
  { tab: "log", row: "#log-work tr:has(> td):not(.tfilters)" },
  { tab: "home", row: "#home tr.click" },
  { tab: "sessions", row: "#ov-sessions tr.click, #ov-sessions .srow" },
];
const SHEET = "#log-work dialog.tqsheet";

// Runs in the page: what of the filter line a phone shows above the rows.
function lineOf(row) {
  const shown = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; };
  const rows = (e) => new Set([...e.children].filter(shown).map((c) => Math.round(c.getBoundingClientRect().top))).size;
  const first = [...document.querySelectorAll(row)].find(shown);
  const loose = [...document.querySelectorAll("#main .tqf > *, #main tr[data-phone=filters]")].filter((e) => shown(e) && !e.closest("dialog[open]"));
  return {
    top: first ? Math.round(first.getBoundingClientRect().top + window.scrollY) : null,
    loose: loose.map((e) => `${e.tagName.toLowerCase()}.${[...e.classList].join(".")}`),
    bars: [...document.querySelectorAll("#main .tqbar")].filter(shown).map(rows).filter((n) => n > 1).length,
    chips: [...document.querySelectorAll("#main .fseg.kb-scroll")].filter(shown).map(rows).filter((n) => n > 1).length,
  };
}

const settle = (page) => page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });

// One pick in the open sheet: `act` makes it, then the view (the URL's hash) must change and the sheet be open
// once the redraw has landed.
async function pick(page, name, act, wait) {
  const before = await page.evaluate(() => location.hash);
  await act();
  await page.waitForFunction((h) => location.hash !== h, before, { timeout: wait });
  await page.waitForLoadState("networkidle");
  await settle(page);
  return (await page.locator(`${SHEET}[open]`).count()) ? [] : [`log sheet: after the ${name} the sheet is shut`];
}

export async function filterCheck(open, origin, out, css, viewport, wait) {
  const errors = [];
  for (const T of FIRST) {
    const { context, page, seen } = await open(viewport, true);
    try {
      await page.goto(`${origin}/#${T.tab}`, { waitUntil: "load" });
      await page.waitForLoadState("networkidle");
      if (css) await page.addStyleTag({ content: css });
      await page.waitForSelector(T.row, { state: "visible", timeout: wait });
      await settle(page);
      const m = await page.evaluate(lineOf, T.row);
      if (m.top == null || m.top > viewport.height) errors.push(`${T.tab}: the first record starts at ${m.top}px, not inside the first screen (${viewport.height}px)`);
      if (m.loose.length) errors.push(`${T.tab}: ${m.loose.length} filter control(s) drawn in the page, not in the Filters sheet (${m.loose.slice(0, 3).join(", ")})`);
      if (m.bars) errors.push(`${T.tab}: ${m.bars} search bar(s) on more than one line`);
      if (m.chips) errors.push(`${T.tab}: ${m.chips} state chip row(s) on more than one line`);
      if (T.tab === "log" && !css) {
        await page.click("#log-work .tqfbtn", { timeout: wait });
        await page.waitForSelector(`${SHEET}[open]`, { state: "visible", timeout: wait });
        await settle(page);
        await page.screenshot({ path: `${out}/filters-sheet.png` });
        const r = await page.evaluate((s) => { const b = document.querySelector(s).getBoundingClientRect(); return { left: b.left, right: b.right, bottom: b.bottom, vw: innerWidth, vh: innerHeight }; }, SHEET);
        if (Math.abs(r.left) > 1 || Math.abs(r.right - r.vw) > 1 || Math.abs(r.bottom - r.vh) > 1) errors.push(`log sheet: spans ${Math.round(r.left)}..${Math.round(r.right)}px to ${Math.round(r.bottom)}px, not a bottom sheet on the ${r.vw}x${r.vh} screen`);
        errors.push(...await pick(page, "sort", () => page.selectOption(`${SHEET} select.tsort`, { index: 1 }), wait));
        errors.push(...await pick(page, "facet tick", async () => {
          await page.click(`${SHEET} details.tfacet > summary`);
          await page.click(`${SHEET} details.tfacet[open] input[data-fv]:not(:checked)`);
        }, wait));
        // The facet's menu stays open for the next tick and covers the sheet; Escape shuts it and leaves the sheet open.
        await page.keyboard.press("Escape");
        if (await page.locator(`${SHEET} details.tfacet[open]`).count()) errors.push("log sheet: Escape left the facet menu open");
        if (!(await page.locator(`${SHEET}[open]`).count())) errors.push("log sheet: Escape in a facet menu shut the sheet");
        errors.push(...await pick(page, "window pick", () => page.click(`${SHEET} .tdays button:not(.on)`), wait));
        const n = await page.locator("#log-work .tqfbtn .n").textContent().catch(() => "");
        // The fixtures' summary is fixed, so only the window (read from the URL) is counted here; table.test.mjs counts the rest.
        if (!(Number(n) >= 1)) errors.push(`log sheet: the Filters button counts "${n}" in force after a window pick`);
        await page.click(`${SHEET} .kb-dlg-foot [data-dlgclose]`);
        if (await page.locator(`${SHEET}[open]`).count()) errors.push("log sheet: Done did not close it");
      }
    } catch (e) {
      const lines = e.message.split("\n");
      errors.push(`${T.tab}: ${lines[0]}${((l) => (l ? ` (${l.trim()})` : ""))(lines.find((l) => /waiting for|intercepts/.test(l)))}`);
    }
    await page.screenshot({ path: `${out}/filters-${T.tab}.png` }).catch(() => {});
    await context.close();
    errors.push(...seen.errors, ...seen.drift);
  }
  return errors;
}
