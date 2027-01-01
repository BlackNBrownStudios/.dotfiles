import assert from "node:assert/strict";
import { join } from "node:path";

export async function checkGallery(browser, staticFile, out) {
  const backgrounds = new Map();
  for (const colorScheme of ["light", "dark"]) {
    for (const width of [390, 1280]) {
      const context = await browser.newContext({ viewport: { width, height: 900 }, colorScheme });
      try {
        const errors = [];
        const page = await context.newPage();
        page.on("pageerror", (e) => errors.push(e.message));
        await context.route("**/*", (route) => {
          const path = new URL(route.request().url()).pathname;
          return path.startsWith("/static/") ? route.fulfill(staticFile(path.slice(8))) : route.abort();
        });
        await page.goto("http://gallery.test/static/gallery.html");
        await page.locator(".tbl.tphone").waitFor();
        assert.equal(await page.locator(".chead").count(), 2);
        assert.equal(await page.locator(".cchip.state").count(), 10);
        assert.equal(await page.locator(".tbl tr[data-phone=row]").count(), 4);
        assert.equal(await page.locator("[data-k=gallery-open]").evaluate((el) => el.open), true);
        assert.equal(await page.locator("[data-k=gallery-closed]").evaluate((el) => el.open), false);
        await page.locator("[data-k=gallery-closed] summary").click();
        assert.equal(await page.locator("[data-k=gallery-closed]").evaluate((el) => el.open), true);
        const layout = await page.evaluate(() => ({
          background: getComputedStyle(document.body).backgroundColor,
          overflow: document.documentElement.scrollWidth > innerWidth,
          table: getComputedStyle(document.querySelector(".tbl")).display,
        }));
        assert.equal(layout.overflow, false, `${colorScheme} at ${width}px overflows`);
        assert.equal(layout.table, width === 390 ? "block" : "table");
        backgrounds.set(colorScheme, layout.background);
        assert.deepEqual(errors, []);
        await page.screenshot({ path: join(out, `gallery-${colorScheme}-${width}.png`), fullPage: true });
      } finally {
        await context.close();
      }
    }
  }
  assert.notEqual(backgrounds.get("light"), backgrounds.get("dark"), "gallery follows both themes");
}
