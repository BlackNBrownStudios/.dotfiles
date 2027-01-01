# hub keys

What each key does, tab by tab. The tabs themselves are in the [README](../README.md#tabs).

## Every tab

| Key | Does |
|---|---|
| `1`-`9`, `0` | Open a tab by its digit: 1 Overview, 2 Home, 3 Reports, 4 Projects, 5 Flow, 6 Sessions, 7 Log, 8 Costs, 9 Settings, 0 Alerts (`hub_core::layout::bar_digit`) |
| Tab, Shift-Tab | Step through every tab but Daily, in layout order, so also Infra, Releases, Schedules, Tasks and Scorecard, which have no digit |
| Left/Right | Step the tab's inner tabs, except while a query is typed or an action is armed |
| `j`/`k`, PgUp/PgDn, space, `g`/`G`, Ctrl-d/Ctrl-u | Scroll, or move the selection on a table |
| `r` | Read again now |
| `o` | Open this tab's Grafana dashboard, or the selected row's own link where the tab has one |
| Esc | Close what is open (Backspace closes most panes too). With `--popup`, once nothing is left to close, quit; without it Esc never quits |
| `q`, Ctrl-C | Quit |

## Shared table

Every table takes these unless its tab's section below says otherwise.

| Key | Does |
|---|---|
| `/` | Type a query: words AND, `key:value` matches a column by prefix (`result:failure`), `key:=value` matches it whole, a repeated key ORs, `-key:value` excludes. Enter applies it, Esc drops the draft |
| `f` | Step the state chip |
| `s` / `S` | Sort by the next column / flip the direction (the header carries ` v` or ` ^`) |
| `x`, Esc | Clear the query, chip and sort |

## Home

| Key | Does |
|---|---|
| Enter | Open the selected row; on PROPOSALS the stream's table, then the record |
| `a` / `d` | On a proposal: accept / reject it |
| `F` | Queue a fix for Since last night's next bad area with none queued, whatever row is selected |

## Daily

| Key | Does |
|---|---|
| `[` / `]`, `t` | The day before / after that has a note, back to today |
| `o`, Enter | Show the outbox (`o` or Esc goes back); Enter opens it in `$EDITOR` in a new tmux window |

## Projects

| Key | Does |
|---|---|
| Enter, Esc | Open the selected project's page, go back to the list |
| `P` | Toggle the selected project's focus |
| `d` | Open Deliverables, `d` or Esc back |
| `t` | Ladder: move the keys to the next table |
| `F` | Opened project: list each NEEDS YOU group's items (Overview), or the Legacy list (Releases) |
| `[` / `]` | Opened project: the older / newer version (Changelog), the previous / next department (Departments) |
| `R` / `A` | Opened project: its channels on Releases / its alerts on Alerts |

## Board rows

On Tasks, and on an opened project's Board inner tab. A closed row takes only `o`.

| Key | Does |
|---|---|
| `c`, Esc | Sort by the next column, clear the view (the shared table's `s` and `x` are Start and Drop here) |
| `a` | Add a row to the selected row's project and owner; `#urgent`, `#high` or `#low` in the text sets its priority |
| `s` | Queue the row (`fleet-dispatch promote`) |
| `d` / `D` | Mark it done with a proof (`pr:N`, a URL) / done unverified, with why |
| `x` / `X` | Drop it with why / as a duplicate of an id |
| `m`, `+` / `-` | Move it (a project, a version `vX.Y.Z`, or both) / one release sooner or later |
| `e`, `p`, `t` / `T` | Edit its text, set its priority, add / remove tags |
| `o` | Open its sheet at the line in `$EDITOR` (one word, else nvim) in a new tmux window |

## Flow

| Key | Does |
|---|---|
| `[` / `]`, `{` / `}` | Step the rail's states and links / the open entry's problems; Enter opens the item a problem names |
| `j`/`k`, Enter | Pick an item, open its detail; `l` then steps the detail's links and Enter follows one |
| `a` / `c` | Open the ACTIONS menu / open it on Cancel. In it `j`/`k` pick, Enter takes a row, `y` confirms (twice for a cancel), Esc steps back |
| `+` / `-` | Raise / lower the item's priority |
| `H` | Hold or release the picked link's stage |
| `C`, `p` | Fold or open CANDIDATES, start the selected one (`fleet-dispatch promote`) |
| `I`, `m` | Fold or open INBOX, tick a line for Apply |
| `?` | Show or hide what the state words mean |

## Sessions

| Key | Does |
|---|---|
| Enter | Open or close the selected session's detail, or a runner's page; `[` / `]` step between runner pages |
| `f` | Step the chip: Live (the opening view), Running, Needs you, Stalled, Ended today, Ended 7d, All |
| `i` `p` `u` `m` `x` `c` `a` | Interrupt, park, unpark, move, stop, cancel, approve the plan. Each asks first, so Esc, never `x`, clears the view here |
| `y`/Enter, `n`/Esc | Run the armed action, drop it; Left/Right pick the account a move goes to |
| `T` | Start a stopped timer; asks first, and says so when none is stopped |

## Log

| Key | Does |
|---|---|
| `n` / `N` | The next / previous section |
| `W`, `A` | Give the keys to the Work or the Actions table (Enter and `/` take the one shown); Esc clears its view, then gives them back |
| `d` | Work: step the window |
| `[` / `]`, `t` | Day: the day before / after, back to today |
| `h`, `j`/`k`, Enter, Esc | Day: list the recorded days, pick one, open it, close the list |
| `a`, `c` | Open Actions, open Changes |
| `s` | Changes: show or hide the sync- and tree-only lines |

## Costs

A key for a section on another inner tab switches to it.

| Key | Does |
|---|---|
| `b` / `B`, `w` | The next / previous cut, the next window |
| `,` / `.` | Spend table: the day before / after; past the newest day is the live last 24h |
| `g`, `v`, `V` | Spend table: step who it groups by, highlight a row, open the highlighted group (on the total: close it) |
| `y` | Open or fold the year, month and day rows |
| `e`, `t` / `T` | Open or fold Sections, step its sort / flip it |
| `K` | Open or fold Consumers |
| `u`, `U`, `i` | Where the tokens go: open or fold it, switch 7d and yesterday, open the next row that has parts |
| `l` | Open or fold What Langfuse sees |

## Alerts

| Key | Does |
|---|---|
| `w` | Open Watches |
| `j`/`k`, Enter | Firing: pick a row, open it under itself |
| `o`, `i` | Firing: open the row's fix PR, go to its queue item on Flow |

## Infra

| Key | Does |
|---|---|
| `n` / `N` | The next / previous section |
| `c` | Give the table keys to the next table on the inner tab |
| Enter | Open the selected machine's page; open the runs table on Runs and the jobs table on Jobs |
| `e` | CI runners: open or fold the runner list |
| `t` | Runs table: show the run times |
| `h` | Jobs table: every run of the selected job, again to go back |
| Enter, `J`/`K` | Jobs table: open the row's log (it follows the tail), scroll it |
| `[` / `]` | An opened run: scroll its jobs |

## Releases, Schedules, Scorecard

| Key | Does |
|---|---|
| Enter, `[` / `]` | Releases, Apps: open the app's pane, then its next older / newer tag's changelog; `F` folds its other environments |
| Enter, `J`/`K` | Schedules: open a row's pane (an agentctl row opens its runner's page), scroll it |
| `n` / `N` | Scorecard: step the sections |
