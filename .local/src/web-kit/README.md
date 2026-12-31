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

What a site writes against (the shell markup, the site switcher, the `kbUi` renderers and the component classes) is `CONTRACT.md`.

## Who uses it, and how a change reaches them

- **agent-web** (this repo) embeds the files with `include_bytes!` and serves them flat under `/static/`. A change here ships with the next agent-web build.
- **trader** (`freqtrade_trading_attempt`) pins a dotfiles commit and a sha256 per file in `web/kit.lock`. A change reaches it only when that lock is bumped.
- **the playground screens gallery** (`unity-core-playground`) pins the same way in `scripts/shots/kit.lock`.

A pinned site's `kit.lock` is JSON: `repo`, `commit`, `path` (this directory) and `files`, a sha256 per kit file it serves. Its image build fetches `fetch-kit.py` at the pinned commit and runs it, so a file whose hash is not the lock's fails the build before any file is written:

```dockerfile
ADD --checksum=sha256:<sha256 of fetch-kit.py> https://raw.githubusercontent.com/BlackNBrownStudios/.dotfiles/<commit>/.local/src/web-kit/fetch-kit.py /tmp/fetch-kit.py
RUN python3 /tmp/fetch-kit.py web/kit.lock web/static/kit
```

`kit-lock bump <site kit.lock> [<commit>]` moves a site to a kit commit (default `origin/main`): it rewrites the lock's commit and every hash, and the Dockerfile's `ADD` line (`--dockerfile`, else whichever of the one beside the lock and the one at the repo root has that line; both having it is refused), so the bump is one commit in the site's repo. To give a site a new kit file, add its name to `files` with any hash and bump. `kit-lock status` lists each site in `~/.config/web-kit/sites` with the pin its origin/HEAD ships, the kit commits since, and whether `CONTRACT.md` changed in between (this README is usage text and never trips it); it exits 1 when one did, since that site then needs a look before its bump. The Sentinel watch `kit-pin-lag` runs it daily, so a lagging site is a red with a bump item, not a surprise. `tests/unit/kit_lock.bats` covers both and the fetch.

A change that breaks `CONTRACT.md` updates every site in the list above: agent-web in the same PR, and every pinned site's lock in its own PR.

## Checks

`tests/agent-web/kit.test.mjs` runs the renderers in a vm, checks that each class they draw has a rule in `ui.css`, and that `ui.css` holds no colour or font of its own. It checks that `components.css` defines each primitive and tone from the tokens alone with its phone block, and that agent-web loads it before `app.css` and never draws or styles the old unprefixed names. It checks that `ui.css`'s phone block holds the field and page-head sizes, and refuses an `app.css` rule that sets a field's font, a field's or page-head control's height, a phone height under 44px, or a button height under 44px or `all:`. `tests/agent-web/text.test.mjs` refuses a hand-built list, error block or fold in agent-web's scripts.

`tests/agent-web/phone/render.mjs` renders agent-web at 390px and 1280px and checks the nav: at 390px the menu shows and opens every group and tab, and Escape closes it; at 1280px the sidebar shows; at both widths there is no sideways scroll. On every tab it drew, a box that holds a table, or any `.kb-scroll`, that is cut sideways must carry the `.kb-scroll` cue; the cue check makes Infra's Runs table wider than its card at 1280px and opens the inner tab strip at 390px, and each must scroll inside its box with the cue, its last column or tab reachable, the page never sideways. Under `--control` the shades are taken off and it must fail on "with no cue". `--wide` shoots every tab at 1280px, holding each to the same cue test, and `--dark` in the dark scheme, for the before-and-after a token change carries. `--no-kit` serves no `kb-shell.js`, and must fail on "no menu button". The one-menu check renders a host's page (`index_for`, the ops site of the test list) at both widths: the bar holds one nav and one button, the switcher's four sites show first in the open menu and the sidebar with Ops marked, and the bar names the open tab. Under `--control` it injects a second menu (an old `.kb-apps` block) and must fail on "second menu". The tap check fails any tab with a visible button, select or text input in `#main` under 44px tall at 390px, and lists the first five; under `--control` it squashes them to 20px, and every tab that has one must report it.
