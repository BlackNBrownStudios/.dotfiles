// The web opening pages use one nine-figure row, three across on a phone. A page is its tab's id:
// Work's opening is Home (`home`).
import { openingStrip } from "./fixtures.mjs";

export const OPENING_CONTROL_CSS = ".kb-opening { display: none !important; }";
const LABELS = openingStrip.map((f) => f.label.text);

function figuresOf(site) {
  const root = document.getElementById(site), row = root.querySelector(".kb-opening");
  const box = (el) => el.getBoundingClientRect();
  const tiles = row ? [...row.querySelectorAll(".kb-tile")] : [];
  return {
    labels: tiles.map((t) => t.querySelector(".tl").textContent),
    shown: tiles.filter((t) => box(t).height > 0).length,
    cols: new Set(tiles.map((t) => Math.round(box(t).left))).size,
    cut: tiles.some((t) => t.scrollWidth > t.clientWidth + 1 || [...t.children].some((c) => c.scrollWidth > c.clientWidth + 1)),
    small: tiles.some((t) => box(t).height < 44),
    links: tiles.every((t) => t.tagName === "A" && t.getAttribute("href")),
    first: row && root.querySelector(".kb-tile, .kcard, #sec-vitals")?.closest(".kb-opening") === row,
    overflow: document.documentElement.scrollWidth > innerWidth + 1,
  };
}

async function openingAt(open, origin, out, css, viewport, wait, site) {
  const errors = [], name = `${site} ${viewport.width}px`;
  const { context, page, seen } = await open(viewport, viewport.width < 900);
  try {
    await page.goto(`${origin}/#${site}`, { waitUntil: "load" });
    await page.waitForSelector(`#${site} .kb-opening`, { state: "attached", timeout: wait });
    await page.evaluate(async () => { await document.fonts.ready; });
    if (css) await page.addStyleTag({ content: css });
    const f = await page.evaluate(figuresOf, site);
    if (JSON.stringify(f.labels) !== JSON.stringify(LABELS)) errors.push(`${name}: opening figure labels or order differ`);
    if (f.shown !== LABELS.length) errors.push(`${name}: ${f.shown} opening figures shown, expected nine`);
    if (f.cols !== (viewport.width < 900 ? 3 : 9)) errors.push(`${name}: ${f.cols} opening columns`);
    if (f.cut || f.overflow) errors.push(`${name}: opening figures cut or page scrolls sideways`);
    if (f.small || !f.links || !f.first) errors.push(`${name}: opening figures need 44px links before the lead and cards`);
    await page.screenshot({ path: `${out}/opening-${site}-${viewport.width}.png` });
  } catch (e) { errors.push(`${name}: ${e.message.split("\n")[0]}`); }
  errors.push(...seen.errors, ...seen.drift);
  await context.close();
  return errors;
}

export async function openingCheck(open, origin, out, css, viewports, wait) {
  const errors = [];
  for (const site of ["kblab", "home", "agents", "ops"]) {
    for (const viewport of viewports) errors.push(...await openingAt(open, origin, out, css, viewport, wait, site));
  }
  return errors;
}
