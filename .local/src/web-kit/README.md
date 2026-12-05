# web-kit

The shared site shell for every kblab site: design tokens, the two fonts, and `<kb-shell>`, the top bar with tabs under group headings. It shows as a fixed sidebar from 900px, and as a menu button with a dropdown below that. There is no build step and no dependency (why this stack: `../docs/ui.md` rule 15): plain CSS and plain JS, in light DOM, so a site's own CSS and server-rendered links work inside it. Beside the shell it holds the renderers every page draws the same way (the section head, error block, fold, clamped record cell and record list) and the primitives a page draws by class (card, tiles, badge).

What the tokens should look like, and how a site uses them, is `../docs/ui.md`; a token change follows it.

| File | What it is |
|---|---|
| `tokens.css` | `:root` surface, accent and status hues with their soft tints, radii, the content cap, type scale, dark mode, the two `@font-face` rules, and the body base |
| `shell.css` | The bar, the sidebar, and the phone dropdown. 900px is the one nav breakpoint |
| `kb-shell.js` | The `<kb-shell>` custom element: adds the menu button, the open tab's name and, for a `.kb-apps` block, the Apps button |
| `ui.css` | The look of what `kb-ui.js` draws: `.sec` head, `.err` block, `details.cfold`, the clamped cells `.c2`, `.c1`, `.c12`, and `table.rec`. Needs `tokens.css` |
| `components.css` | The primitives a page draws by class: `.kb-card`, `.kb-tiles` and `.kb-tile`, `.kb-badge`, with their tones and phone layout. Needs `tokens.css` |
| `kb-ui.js` | A plain script (not a module) defining one global, `kbUi`: `secHead`, `pageHead`, `errPanel`, `fold`, `tblRec`, `clamp2`, `clamp1`, `rec2`, `dialog` and its calls, `esc` |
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
- The open tab is the item with `aria-current`. A page that switches tabs without a load moves the attribute, and the name on the bar follows it.
- The bar label is the item's `data-title`, else its first text node, so a count after the name is not read as part of it.
- Other children under `.kb-nav` (agent-web's section outline) are allowed. Style them in the site.
- `.kb-foot` sits at the bottom of the sidebar.
- From 900px `.kb-main` sits left, beside the sidebar, up to `--page-max` wide. A site does not centre its content again inside it.
- `tokens.css` names the fonts relative to itself (`url(inter.woff2?v={{v}})`), so serve the fonts beside it. A site that versions its assets substitutes `{{v}}`; one that does not serves the literal query, which is ignored.

### Apps menu

A site that links to its sibling apps renders them as a `.kb-apps` block. It is optional: with no `.kb-apps` the element does nothing, so a site without one is unchanged.

```html
<kb-shell>
  <a class="kb-brand" href="/">trader</a>
  <nav class="kb-apps" aria-label="Apps">
    <a href="https://hub.example/">Hub</a>
    <a href="https://notes.example/" aria-current="true">Notes</a>
  </nav>
  <nav class="kb-nav" aria-label="Sections">...</nav>
</kb-shell>
```

- `.kb-apps` is a direct child of `<kb-shell>`. Its items are plain `<a href>` children, and the site writes the names and URLs. The kit holds no app list.
- Without JS the links show as a wrapped strip of chips on the bar. When the script runs the strip collapses behind the button, so content below moves up one row.
- With JS the element inserts an `Apps` button before `.kb-apps`, with `aria-expanded` and `aria-controls`. The links hide until the button opens them as a dropdown under the bar, at any width. A pick, a tap outside, tabbing out of the bar, or Escape closes it, and a pick or Escape returns focus to the button. Opening it closes the phone menu, and the other way round.
- The element marks the open state with `apps-open` on `<kb-shell>`, the way `open` marks the phone menu.
- A link with `aria-current` shows as the current app.
- One app on several hosts (agent-web: the front host, `work.`, `agents.`, `ops.`) renders the block per host from one site list, with the open site's link marked `aria-current` and the brand an `<a>` to the front site. Keep a session cookie host-only (`__Host-` name, no `Domain`): every host of one parent domain is the same site, so `SameSite` does not keep them apart, and a parent-domain cookie reaches every service under it. Check a write's `Origin` against its own host exactly.

## Renderers

A page draws these through `kbUi` and never hand-builds the markup (ui.md rules 9 and 16). Every argument named html is already escaped; every text argument is escaped inside.

| Call | Draws |
|---|---|
| `secHead(id, title, n, level, tag)` | `<h2 class="sec" id="sec-<id>">` with the title and its count; `level` `warn` or `bad` hues the title |
| `pageHead(id, title, n, action, level)` | a page's head (ui.md rule 7): `.kb-phead`, the `secHead` title on the left and its one action (html) on the right |
| `dialog(id, title, body, {submit})` | the one create or edit form (ui.md rule 7): a native `<dialog class="kb-dlg">` holding `#<id>-form`, fields (html) in `#<id>-body`, `#<id>-msg` and Cancel and submit in the foot; a centred panel at desktop width, a bottom sheet at phone width. Body classes: a `label` over its field, `.kb-dlg-row` for fields side by side (stacked at phone width), `<fieldset class="kb-dlg-checks">` for a set of checkboxes |
| `dialogButton(id, label, kind)` | the head's button that opens dialog `id` (`data-dlgopen`); `data-dlgclose` or a backdrop click closes it, with no wiring |
| `dialogMount(id, title, body, o)`, `dialogOpen(id)`, `dialogClose(id)`, `dialogSay(id, msg, busy, busyLabel)` | mount once at the end of `<body>`, outside every repainted element, so a re-read never wipes a draft; open with its `[autofocus]` field focused, else its first field; close; say a message and set the submit button busy |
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

## Components

`components.css` holds the primitives a page draws by class, the same on every site (ui.md rule 15: plain classes over the tokens, no build step). It uses only `tokens.css` values; a site adds its own variants (agent-web's `.kb-tiles.roomy`, `.kb-tile.zero`) in its own CSS, loaded after it, and gives these names no other meaning. A tone is `data-tone="ok"`, `"warn"` or `"bad"`, the status hues of ui.md rule 4.

| Class | What it is | Markup |
|---|---|---|
| `.kb-card` | One opened record or block of text: a panel with a hairline border and the card radius; tighter padding at phone width | `<div class="kb-card">...</div>` |
| `.kb-tiles` | A grid of KPI tiles, as many across as fit at 104px or more | `<div class="kb-tiles">tiles</div>` |
| `.kb-tile` | One KPI: a label (`.tl`) over its value (`.tv`), an optional sub line (`.ts1`). `--c` (inline style) or `data-tone` hues the value; `.on` marks the selected one. A `<button>` filters, an `<a>` links | `<button class="kb-tile on" data-tone="bad"><span class="tl">STUCK</span><span class="tv">3</span></button>` |
| `.kb-badge` | A count on a tab or a button, in the broken hue unless `data-tone` says `ok` or `warn` | `<span class="kb-badge">2</span>` |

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
ADD --checksum=sha256:<sha256 of fetch-kit.py> https://raw.githubusercontent.com/Kblack0610/.dotfiles/<commit>/.local/src/web-kit/fetch-kit.py /tmp/fetch-kit.py
RUN python3 /tmp/fetch-kit.py web/kit.lock web/static/kit
```

`kit-lock bump <site kit.lock> [<commit>]` moves a site to a kit commit (default `origin/main`): it rewrites the lock's commit and every hash, and the Dockerfile's `ADD` line, so the bump is one commit in the site's repo. To give a site a new kit file, add its name to `files` with any hash and bump. `kit-lock status` lists each site in `~/.config/web-kit/sites` with the pin its origin/HEAD ships, the kit commits since, and whether this README changed in between; it exits 1 when one did, since that site then needs a look before its bump. The Sentinel watch `kit-pin-lag` runs it daily, so a lagging site is a red with a bump item, not a surprise. `tests/unit/kit_lock.bats` covers both and the fetch.

A change that breaks the markup contract updates every site in the list above: agent-web in the same PR, and every pinned site's lock in its own PR.

## Checks

`tests/agent-web/kit.test.mjs` runs the renderers in a vm, checks that each class they draw has a rule in `ui.css`, and that `ui.css` holds no colour or font of its own. It checks that `components.css` defines each primitive and tone from the tokens alone with its phone block, and that agent-web loads it before `app.css` and never draws or styles the old unprefixed names. `tests/agent-web/text.test.mjs` refuses a hand-built list, error block or fold in agent-web's scripts.

`tests/agent-web/phone/render.mjs` renders agent-web at 390px and 1280px and checks the nav: at 390px the menu shows and opens every group and tab, and Escape closes it; at 1280px the sidebar shows; at both widths there is no sideways scroll. `--wide` shoots every tab at 1280px and `--dark` in the dark scheme, for the before-and-after a token change carries. `--no-kit` serves no `kb-shell.js`, and must fail on "no menu button". It also injects a `.kb-apps` block and checks both widths with and without the script: no script shows every link as an anchor, and with it Tab reaches the Apps button, Enter opens the list, Escape closes it and returns focus, and `aria-expanded` follows.
