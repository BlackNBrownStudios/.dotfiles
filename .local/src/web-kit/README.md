# web-kit

The shared site shell for every kblab site: design tokens, the two fonts, and `<kb-shell>`, the top bar with tabs under group headings. It shows as a fixed sidebar from 900px, and as a menu button with a dropdown below that. There is no build step and no dependency (why this stack: `../docs/ui.md` rule 15): plain CSS and plain JS, in light DOM, so a site's own CSS and server-rendered links work inside it. Beside the shell it holds the renderers every page draws the same way (the section head, error block, fold, clamped record cell and record list) and the primitives a page draws by class (card, tiles, badge).

What the tokens should look like, and how a site uses them, is `../docs/ui.md`; a token change follows it.

| File | What it is |
|---|---|
| `tokens.css` | `:root` surface, accent and status hues with their soft tints, radii, the content cap, the 4px spacing scale and sidebar width, type scale, dark mode, the two `@font-face` rules, and the body base |
| `shell.css` | The bar, the sidebar, and the phone dropdown. 900px is the one nav breakpoint |
| `kb-shell.js` | The `<kb-shell>` custom element: adds the menu button and the open tab's name |
| `ui.css` | The look of what `kb-ui.js` draws: `.sec` head, `.err` block, `details.cfold`, the clamped cells `.c2`, `.c1`, `.c12`, and `table.rec`. Needs `tokens.css` |
| `components.css` | The primitives a page draws by class: `.kb-card`, `.kb-tiles` and `.kb-tile`, `.kb-badge`, `.kb-scroll` and `.kb-rowcard`, with their tones and phone layout. Needs `tokens.css` |
| `kb-ui.js` | A plain script (not a module) defining one global, `kbUi`: `secHead`, `pageHead`, `errPanel`, `fold`, `tblRec`, `clamp2`, `clamp1`, `rec2`, `dialog`, `sheet` and the dialog calls, `esc` |
| `inter.woff2`, `jetbrains-mono.woff2` | Latin-subset fonts, with their OFL licences beside them |

## Markup contract

The site renders the whole nav as HTML. The element only adds the phone menu, so without JS the nav still shows: as the sidebar on a wide screen, and as a wrapped strip on a phone.

```html
<link rel="stylesheet" href="/static/tokens.css">
<link rel="stylesheet" href="/static/shell.css">
<script type="module" src="/static/kb-shell.js"></script>

<kb-shell>
  <span class="kb-menu-badge">3</span>        <!-- optional: moved onto the menu button -->
  <a class="kb-brand" href="/">trader</a>
  <nav class="kb-nav" aria-label="Sections">
    <div class="kb-group">Now</div>
    <a href="/" aria-current="page">Overview</a>
    <a href="/suggestions">Suggestions</a>
    <div class="kb-group">Evidence</div>
    <a href="/strategies">Strategies</a>
    <div class="kb-foot">ken <form method="post" action="/logout"><button>Sign out</button></form></div>
  </nav>
</kb-shell>
<main class="kb-main">...</main>
```

- Items are the direct `<a>` or `<button>` children of `.kb-nav`. Use links for a multi-page site and buttons for a hash-routed one.
- The open tab is the item with `aria-current` that is not a `.kb-site` (a site switcher's link). A page that switches tabs without a load moves the attribute, and the name on the bar follows it.
- The bar label is the item's `data-title`, else its first text node, so a count after the name is not read as part of it.
- `.kb-foot` sits at the bottom of the sidebar.
- From 900px `.kb-main` sits left, beside the sidebar, up to `--page-max` wide. A site does not centre its content again inside it.
- `tokens.css` names the fonts relative to itself (`url(inter.woff2?v={{v}})`), so serve the fonts beside it. A site that versions its assets substitutes `{{v}}`; one that does not serves the literal query, which is ignored.

### Site switcher

A site served on several hosts (agent-web: the front host, `work.`, `agents.`, `ops.`) lists its sites as the first group of `.kb-nav`, then the open site's own groups (never a heading repeating its name), so a phone has one menu button and a desktop one sidebar. There is no second menu: the kit has no Apps dropdown.

```html
<nav class="kb-nav" aria-label="Sections">
  <div class="kb-group">Sites</div>
  <a class="kb-site" href="https://kblab.example">Overview</a>
  <a class="kb-site" href="https://ops.example" aria-current="true">Ops</a>
  <div class="kb-group">Health</div>
  <button>Alerts</button>
  <button aria-current="page">Infra</button>
  ...
</nav>
```

- Each site is an `<a class="kb-site" href>` item, rendered by the site from its one site list. The kit holds no site list.
- The open site is marked `aria-current="true"`: accent text, no fill, and never the bar's label, which stays the open tab's.
- The brand is an `<a>` to the front site. Keep a session cookie host-only (`__Host-` name, no `Domain`): every host of one parent domain is the same site, so `SameSite` does not keep them apart, and a parent-domain cookie reaches every service under it. Check a write's `Origin` against its own host exactly.
- An outside tool (Grafana, a status page) is not a site and goes in no menu: a site lists it on a page of its own.

## Renderers

A page draws these through `kbUi` and never hand-builds the markup (ui.md rules 9 and 16). Every argument named html is already escaped; every text argument is escaped inside.

| Call | Draws |
|---|---|
| `secHead(id, title, n, level, tag)` | `<h2 class="sec" id="sec-<id>">` with the title and its count; `level` `warn` or `bad` hues the title |
| `pageHead(id, title, n, action, level)` | a page's head (ui.md rule 7): `.kb-phead`, the `secHead` title on the left and its one action (html) on the right |
| `dialog(id, title, body, {submit})` | the one create or edit form (ui.md rule 7): a native `<dialog class="kb-dlg">` holding `#<id>-form`, fields (html) in `#<id>-body`, `#<id>-msg` and Cancel and submit in the foot; a centred panel at desktop width, a bottom sheet at phone width. Body classes: a `label` over its field, `.kb-dlg-row` for fields side by side (stacked at phone width), `<fieldset class="kb-dlg-checks">` for a set of checkboxes |
| `sheet(id, title, body, {cls})` | a dialog of controls that act as they change (a table's filters): no form or submit, a close button that takes focus, Done in the foot, the controls in `.kb-dlg-sb` (no field rules, so a page may lay them out in place while it is shut); opened by `data-dlgopen` like `dialog` |
| `dialogButton(id, label, kind)` | the head's button that opens dialog `id` (`data-dlgopen`); `data-dlgclose` or a backdrop click closes it, with no wiring |
| `dialogMount(id, title, body, o)`, `dialogOpen(id)`, `dialogClose(id)`, `dialogSay(id, msg)` | mount once at the end of `<body>`, outside every repainted element, so a re-read never wipes a draft; open with its `[autofocus]` field focused, else its first field; close; say a message. The submit carries `data-pending="<id>"`, so the site's write layer (agent-web's mutate, `pending: id`) marks it busy while the write runs |
| `errPanel(msg, {card, tag, id, cls})` | `.err`, the error hue; an empty `msg` keeps a line's height as a live region |
| `fold(cls, summary, inner, {k, id, open, attrs, sum})` | the one `<details>`; class `cfold` takes `ui.css`'s quiet summary |
| `tblRec(rows, cls)` | a record list as `table.rec`: each row its cells (html), or `{cells, cls}`; cells are drawn as sent |
| `clamp2(html, full)`, `clamp1(html, full)` | a cell cut to two lines (`.c2`), or to one that opens to two on hover and in the selected row (`.c12`); `full` is the whole text in the title |
| `rec2(html, full, sub, subFull)` | the record cell of ui.md rule 9: the name on line one over a muted second line (`.c1`), so every row is the same two lines high |

```html
<link rel="stylesheet" href="/static/tokens.css">
<link rel="stylesheet" href="/static/ui.css">
<script src="/static/kb-ui.js"></script>
<script>main.innerHTML = kbUi.secHead("runs", "Runs", 12) + kbUi.tblRec([[kbUi.rec2("a", "a", "where", "where"), "3 min"]]);</script>
```

`ui.css` uses only `tokens.css` values, and a site overrides a rule in its own CSS, after this file. It defines `.muted`, `.sec`, `.err`, `.c1`, `.c2`, `.c12`, `table.rec` and `details.cfold`, so a site's own CSS gives those names no other meaning.

`ui.css` also owns every field's text: a field takes the page's face, and at phone width (`@media (max-width: 760px)`) every field is 16px text in a 44px box and every page-head control (`.kb-pact`) and every button in the page body (`.kb-main :is(button, .btn)`: row buttons, filter chips, tile buttons) is 44px tall (ui.md rule 14). A site's own field rule sets the box (border, fill, padding), never `font` or `font-size`, and sets no height on a field at phone width or on a `.kb-pact` control, no phone height under 44px on anything, and no height under 44px or `all:` on a button, or it undercuts those sizes.

## Components

`components.css` holds the primitives a page draws by class, the same on every site (ui.md rule 15: plain classes over the tokens, no build step). It uses only `tokens.css` values; a site adds its own variants (agent-web's `.kb-tiles.roomy`, `.kb-tile.zero`) in its own CSS, loaded after it, and gives these names no other meaning. A tone is `data-tone="ok"`, `"warn"` or `"bad"`, the status hues of ui.md rule 4.

| Class | What it is | Markup |
|---|---|---|
| `.kb-card` | One opened record or block of text: a panel with a hairline border and the card radius; tighter padding at phone width | `<div class="kb-card">...</div>` |
| `.kb-tiles` | A grid of KPI tiles, as many across as fit at 104px or more | `<div class="kb-tiles">tiles</div>` |
| `.kb-tile` | One KPI: a label (`.tl`) over its value (`.tv`), with an optional unit or split (`.ts1`) right after the value, drawn inline beside it in muted text (ui.md rule 8). `--c` (inline style) or `data-tone` hues the value; `.on` marks the selected one. A `<button>` filters, an `<a>` links | `<button class="kb-tile on" data-tone="bad"><span class="tl">STUCK</span><span class="tv">3</span></button>` |
| `.kb-badge` | A count on a tab or a button, in the broken hue unless `data-tone` says `ok` or `warn` | `<span class="kb-badge">2</span>` |
| `.kb-rowcard` | One record of a list at phone width (ui.md rule 9); above 760px it styles nothing, so the dense table stands. The row carries the class and `--facts`, how many facts it shows; each child a `data-role`: `lead` (title), `status` (state, a pill), `glance` (a fact, the last with `data-last`), `act` (buttons) or `rest` (shown only opened). `.tx` opens it: each column a line, named by its `data-label` | `<tr class="kb-rowcard" style="--facts:1"><td data-role="lead">Name</td><td data-role="status">ok</td><td data-role="glance" data-last>2h</td></tr>` |
| `.kb-scroll` | A box whose content can be wider than it (a table, a strip of tabs or tiles): it scrolls sideways and shades each edge with more beyond it, since a phone or an overlay scrollbar shows no bar until it moves. The covers that hide a shade at its end are drawn in `--kb-scroll-bg`, the colour under the box: `.kb-card` sets it, a site's own panel sets it too, and the page's `--bg` is the default. Fill the box with `background-color`, never the `background` shorthand, which drops the shades | `<div class="kb-card kb-scroll"><table>...</table></div>` |

A tile's `.tl`, `.tv` and `.ts1` are defined only inside `.kb-tile`, so a site may use those names for something else elsewhere. `errPanel`'s `card` option draws `kb-card`, so a site that passes it serves `components.css`: a pinned site adds the name to its `kit.lock` `files` and bumps.

```html
<link rel="stylesheet" href="/static/tokens.css">
<link rel="stylesheet" href="/static/components.css">
<link rel="stylesheet" href="/static/site.css">   <!-- the site's own rules, after the kit -->
```

## Who uses it, and how a change reaches them

- **agent-web** (this repo) embeds the files with `include_bytes!` and serves them flat under `/static/`. A change here ships with the next agent-web build.
- **trader** (`freqtrade_trading_attempt`) pins a dotfiles commit and a sha256 per file in `web/kit.lock`. A change reaches it only when that lock is bumped.
- **the playground screens gallery** (`unity-core-playground`) pins the same way in `scripts/shots/kit.lock`.

A pinned site's `kit.lock` is JSON: `repo`, `commit`, `path` (this directory) and `files`, a sha256 per kit file it serves. Its image build fetches `fetch-kit.py` at the pinned commit and runs it, so a file whose hash is not the lock's fails the build before any file is written:

```dockerfile
ADD --checksum=sha256:<sha256 of fetch-kit.py> https://raw.githubusercontent.com/BlackNBrownStudios/.dotfiles/<commit>/.local/src/web-kit/fetch-kit.py /tmp/fetch-kit.py
RUN python3 /tmp/fetch-kit.py web/kit.lock web/static/kit
```

`kit-lock bump <site kit.lock> [<commit>]` moves a site to a kit commit (default `origin/main`): it rewrites the lock's commit and every hash, and the Dockerfile's `ADD` line (`--dockerfile`, else whichever of the one beside the lock and the one at the repo root has that line; both having it is refused), so the bump is one commit in the site's repo. To give a site a new kit file, add its name to `files` with any hash and bump. `kit-lock status` lists each site in `~/.config/web-kit/sites` with the pin its origin/HEAD ships, the kit commits since, and whether this README changed in between; it exits 1 when one did, since that site then needs a look before its bump. The Sentinel watch `kit-pin-lag` runs it daily, so a lagging site is a red with a bump item, not a surprise. `tests/unit/kit_lock.bats` covers both and the fetch.

A change that breaks the markup contract updates every site in the list above: agent-web in the same PR, and every pinned site's lock in its own PR.

## Checks

`tests/agent-web/kit.test.mjs` runs the renderers in a vm, checks that each class they draw has a rule in `ui.css`, and that `ui.css` holds no colour or font of its own. It checks that `components.css` defines each primitive and tone from the tokens alone with its phone block, and that agent-web loads it before `app.css` and never draws or styles the old unprefixed names. It checks that `ui.css`'s phone block holds the field and page-head sizes, and refuses an `app.css` rule that sets a field's font, a field's or page-head control's height, a phone height under 44px, or a button height under 44px or `all:`. `tests/agent-web/text.test.mjs` refuses a hand-built list, error block or fold in agent-web's scripts.

`tests/agent-web/phone/render.mjs` renders agent-web at 390px and 1280px and checks the nav: at 390px the menu shows and opens every group and tab, and Escape closes it; at 1280px the sidebar shows; at both widths there is no sideways scroll. On every tab it drew, a box that holds a table, or any `.kb-scroll`, that is cut sideways must carry the `.kb-scroll` cue; the cue check makes Infra's Runs table wider than its card at 1280px and opens the inner tab strip at 390px, and each must scroll inside its box with the cue, its last column or tab reachable, the page never sideways. Under `--control` the shades are taken off and it must fail on "with no cue". `--wide` shoots every tab at 1280px, holding each to the same cue test, and `--dark` in the dark scheme, for the before-and-after a token change carries. `--no-kit` serves no `kb-shell.js`, and must fail on "no menu button". The one-menu check renders a host's page (`index_for`, the ops site of the test list) at both widths: the bar holds one nav and one button, the switcher's four sites show first in the open menu and the sidebar with Ops marked, and the bar names the open tab. Under `--control` it injects a second menu (an old `.kb-apps` block) and must fail on "second menu". The tap check fails any tab with a visible button, select or text input in `#main` under 44px tall at 390px, and lists the first five; under `--control` it squashes them to 20px, and every tab that has one must report it.
