import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const root = new URL("../../.local/src/", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const html = read("agent-web/static/gallery.html");
const files = [...html.matchAll(/<script src="\/static\/([^?]+)\?v=/g)].map((m) => m[1]);
const gallery = { innerHTML: "" };
const context = vm.createContext({ document: { getElementById: () => gallery, addEventListener() {} } });
for (const file of files) vm.runInContext(read(file === "kb-ui.js" ? "web-kit/kb-ui.js" : `agent-web/static/${file}`), context, { filename: file });

test("gallery loads the live pieces and draws every requested sample", () => {
  for (const title of ["Card head", "Facts", "Pills", "Folds", "Tables"]) assert.ok(gallery.innerHTML.includes(title), title);
  for (const cls of ["chead", "ctitle", "cchip state ok", "cchip state warn", "cchip state bad", "cchip state neutral", "tbl"]) assert.ok(gallery.innerHTML.includes(`class="${cls}"`), cls);
  assert.match(gallery.innerHTML, /<dl><dt>Project<\/dt><dd>Sample project<\/dd>/);
  assert.match(gallery.innerHTML, /data-k="gallery-closed"><summary>Closed detail/);
  assert.match(gallery.innerHTML, /data-k="gallery-open" open><summary>Open detail/);
  assert.match(gallery.innerHTML, /data-role="lead"/);
  assert.match(gallery.innerHTML, /data-role="status"/);
  assert.match(gallery.innerHTML, /data-named/);
  assert.match(gallery.innerHTML, /No sample records/);
  assert.ok(gallery.innerHTML.includes(vm.runInContext('statePill(NO_DATA, "neutral")', context)));
});

test("gallery escapes sample values through the live renderers", () => {
  vm.runInContext('GALLERY_FACTS.push(["<label>", "<script>sample</script>"]);', context);
  const drawn = vm.runInContext("galleryDraw()", context);
  assert.match(drawn, /&lt;label&gt;/);
  assert.match(drawn, /&lt;script&gt;sample&lt;\/script&gt;/);
  assert.ok(!drawn.includes("<script>sample"));
});

test("gallery is embedded, linked and uses the shared theme and versioned assets", () => {
  const assets = read("agent-web/src/assets.rs");
  for (const file of ["gallery.html", "gallery.js"]) assert.ok(assets.includes(`include_bytes!("../static/${file}")`));
  assert.match(html, /<main id="main" class="kb-main">/);
  assert.match(assets, /ctype == CSS \|\| ctype == HTML/);
  assert.match(read("agent-web/src/index.html"), /href="\/static\/gallery.html\?v=\{\{v\}\}">Gallery/);
  for (const sheet of ["tokens.css", "ui.css", "components.css", "app.css"]) assert.ok(html.includes(`/static/${sheet}?v={{v}}`));
  assert.match(read("web-kit/tokens.css"), /prefers-color-scheme: dark/);
  assert.ok(!html.includes("<style"), "gallery carries no second palette");
});
