# Tmux Integration Scripts

Scripts for tmux session management, agent orchestration, and productivity workflows.

**Writing a new panel?** Copy `_skeleton.sh` (it runs as-is) and read `CONVENTIONS.md` for why
each rule is the way it is. The shared floor is `panel-lib.sh`; `tests/integ/panel_conformance.bats`
and `tests/unit/panel_lib.bats` enforce it, so a panel that skips the conventions fails
`make -C tests test-fast`. This README stays user-facing - which key opens what.

## Scripts

| Script | Keybinding | Description |
|--------|------------|-------------|
| `editor.sh` | `Prefix+Space` | ONE editor per session, at window 1, rooted where the session was born. Press it anywhere to go there, press it again to come back to the exact window you left. Created lazily on the first press, so a session you never edit in never pays for one. Space because its stock binding (next-layout) is the only one nothing here wanted: no existing key was moved. |
| `sessionizer.sh` | `Prefix+f` | Jump to a repo or a worktree. The list is git repos under the search roots, the directories the manifests declare, and everything in `~/.worktrees` - not every directory under the roots. `ctrl-n` on a row starts a new Claude in a fresh worktree of it (`wt new --claude`). |
| `worktree.sh` (`wt`) | `Prefix+F` / `Prefix+X` | One worktree per piece of work. `F` cuts a fresh worktree off the repo the current pane is in and lands you in a session named after it; `X` tears the current one down - kills the session and reaps the worktree, safe to press from inside it. No pickers. `worktree.sh` keeps the usage text, globals, picker and verb dispatch; the functions live in `lib/worktree-{repo,state,rows,new,reap,archive,done,orphans}.sh`. |
| `tmx` (`fleet/src/tmx/`) | `Prefix+P` / `C-h` / `N` / `H` | Server layer: one tree of every world, session and window (collapsed to the worlds); toggle hub <-> lab; today's daily; the lab projects index |
| `tmx scratch` (`fleet/src/tmx/scratch.rs`) | `Prefix+A` / `Prefix+F` in it | One scratch Claude in a full-screen popup to paste into; `F` inside sends the conversation to its own lab session and takes you there |
| `agent-panel` (Rust) | `Prefix+g` | View/select Claude agent windows (`agent-panel next` jumps to the next needing attention). `ctrl-n` starts a new Claude in a fresh worktree of the selected agent's repo (`wt new --claude`); `--query` opens it already filtered. Cross-platform binary; see `../agent-panel/`. |
| `tags.sh` | `Prefix+t` / `Prefix+w` | Tag windows important/pinned/agent or group them, and favourite a session (`Prefix+t f`); also on PATH as `tmux-tags` |
| `muxpoon` (submodule, `../muxpoon/`) | `Prefix+a` / `M-1`..`M-4` / `Prefix+e` | Window slots, its own public repo: `Prefix+a` pins this window to the next slot (again unpins), so two windows of one session take two slots. `M-1`..`M-4` jump to a slot on any server, and a slot whose window has closed lands on its session; `Prefix+e` opens the list in `$EDITOR` to reorder or unpin; `Esc` or `q` saves and closes. `.tmux.conf` keeps the list in `~/.local/state/tmx/harpoon`, and it survives a kill-server. Also on PATH as `muxpoon`. |
| `projects-finder` (Rust, `.local/src/fleet/src/projects_finder`) | `Prefix+p` | Full screen, like `Prefix+g`. Every profile's projects, main ones first (drafts behind `d`), each with its stage, open count and urgent count. The selected project's card and open rows show on the right (`hub --once --tab 'projects <profile>/<name>'`); `ctrl-/` moves the preview below, hides it, brings it back. `1`-`9`, Enter or `o` opens that project's rows under its card on the hub Projects tab (`hub tab projects <profile>/<name>`), where its tasks are added, moved, edited, rewaved and closed. `e` opens the sheet in the hub notes nvim (`tmx open hub <sheet>`). `a`, `g` and `c` reach the repo the project lives in (`project_repo_path`, project-map.json): its agents (`agent-panel --query`), its session (`sessionizer.sh <repo>`), or a new Claude in a fresh worktree (`wt new --claude`); a notes-only project says it has no repo. `n` new, `s` stage, `x` archive. `/` searches. Also nvim `<leader>np`. |
| `fleet-view` (Rust, `.local/src/fleet/src/fleet_view/`) | `Prefix+C-g` | The headless layer `agent-panel` structurally cannot see: agentctl runners, sentinel watches, pending asks, and agents living in OTHER sessions (agent-panel only finds agents owning a pane in the current session). It is the place to act (start, stop or restart a runner, answer an ask, open a journal); the hub board shows the same runners, watches and asks read-only, so it stays. |
| `hub` | `Prefix+i` (Home tab), window `hub:board` | Every hub board as one Rust app (`.local/src/hub-tui`), a tab per board in `hub_core::layout` order (`hub tabs` lists them; the TUI digits skip Daily, which `hub tab daily` opens, see the hub-tui README Keys table). `Prefix+i` lands on the Home tab: it runs `tmx board` (`hub tab home`, then `tmx goto hub hub:board`), which rebuilds the window if it was killed. Digits inside reach the other tabs. `q` in hub closes the window and shows the one before it. The board's data is written by systemd timers (`fleet-state.timer` runs `fleet-sessions tick` every minute, `day-log.timer` runs `day-log snapshot` every 5), so nothing depends on the window being open. Usage, keys and troubleshooting: `.local/src/hub-tui/README.md` |
| `claude-status` | Status bar | Agent status in the tmux status line: a fleet crate front, `.local/src/fleet/src/claude_status.rs` |

## Keys

`keys` (`Prefix+K`, or `Super+A k` then `a`/`h`/`t`/`n` for one layer) is every live key with what it is for, full screen, a tab per layer (all, Hyprland, tmux, nvim): tab / shift-tab switch, type to filter, ctrl-/ shows the command. `keys tmux` opens one tab. Each row is the bind's own `-N` note, so a new bind in `.tmux.conf` gets one (`tests/unit/tmux_keys_doc.bats` fails without it). muxpoon's `Prefix+a` / `Prefix+C-a` / `Prefix+e` / `M-1`..`M-4` come from its plugin. The prefix is `C-b`. Why a key is the key it is lives in the comment above its bind in `.tmux.conf`.

Key usage: `.tmux.conf` ends with `keys wrap-tmux`, which makes every bind (copy mode and the mouse aside) log its presses to `~/.local/state/keys/usage.tsv`, note and command kept. `keys --usage [days]` lists every key with its presses and last use, least used first, so a key never pressed shows as 0.

## Window Tags

`tags.sh` (on PATH as `tmux-tags`) marks windows so you, your scripts, and your
agents can tell them apart. A tag is a tmux **window user-option** (`@tag_*`),
not part of the window name: the `.zshrc` precmd hook rewrites window names to
the git branch on every prompt, so a name-based marker never survives.

- `Prefix+t` then `i` important, `p` pinned, `a` agent, `g` group:<name>,
  `x` clear, `l` list. It is a native one-shot key table, so one key and you
  are back to normal.
- Status bar shows `*` for important and `+` for pinned.
- `Prefix+w` is the window chooser with a tag column; `Prefix+C-w` filters to
  tagged windows only.
- `tmux-tags pick` is an fzf picker over **every** window where you tag the row **under
  the cursor**: `C-i` important, `C-p` pinned, `C-a` agent, `C-x` clear, `Enter`
  jumps. The list reloads in place so the tag column updates as you go.
  This popup exists because tmux has no user-bindable key table for
  `choose-tree` - cursor-directed tagging cannot live in `Prefix+w`.

Scripts and agents query it:

```sh
tmux-tags ls --json                    # every tagged window, structured
tmux-tags targets --tag important      # bare @N ids, one per line
tmux-tags protected -t @66             # exit 0 if pinned/important
tmux-tags gather --tag group:work --into work   # a tag is a group
```

`wind-down` refuses to kill a window tagged `pinned` or `important`.

Tags are **server-lifetime only** - they do not survive `tmux kill-server` or a
reboot. That is deliberate; for windows that should come back tagged, declare
them in the session manager's config and have the window tag itself on startup.

### Favourite sessions

`Prefix+t f` favourites the session you are in, and pressing it again unfavourites it. A favourite is the session option `@fav`, server-lifetime like a tag. It is a mark only: wind-down protects `pinned` and `important` windows, not favourites. It is marked in four places:

- the status bar: a yellow star before the agent counts
- `Prefix+P` (`tmx pick`): a star in front of the session's row
- `Prefix+w`: `[fav]` after the session's window count
- `Prefix+g` (agent-panel): `fav` in the tag column of every agent in the session

```sh
tmux-tags fav                 # toggle the current session
tmux-tags fav on -t dotfiles  # or on / off for a named session
tmux-tags fav ls              # favourite sessions, one per line
```

## Servers (`Prefix+P`, `tmx`)

The layer **above** sessions. tmux has four:

```
server   one per SOCKET   <- tmx (fleet/src/tmx)
  session   hub, lab, ...
    window
      pane
```

Each world owns a socket, so one `tmux kill-server` takes out exactly one world.

| Keys / command | What |
|---|---|
| `Prefix+w` | **the sessions of the current world** - choose-tree, unchanged |
| `Prefix+P` | **every world as a tree**: opens collapsed to the worlds; Enter goes to a world, session or window, Tab folds or unfolds a world (also bare `tmx`) |
| `Prefix+C-h` | **the other world**: hub goes to lab, anywhere else goes to hub, back on the window you left (`tmx toggle`) |
| `Prefix+N` | **the hub notes as you left them**, on whatever note was open (`tmx page hub`) |
| `Prefix+C-n` | **today's daily** on hub, put back if you wandered off it (`tmx root hub`) |
| `Prefix+H` | **the lab notes**: the projects index (`lab/projects/index.md`) in the hub editor (`tmx open hub`) |
| `tmx ls` | every server + session counts |
| `tmx recent [--list \| <session>]` | **reopen a session closed in the last 7 days**: pick from the list (or give a name, or `--list` to print it, newest first, with its age); it comes back under the same name on the same server, in the directory it started in. A new shell: what ran in its windows is not restored. Every arrival (`tmx mark`) refreshes one record per session in `~/.local/state/tmx/sessions/`, so it lists sessions you have been in, and its age is the last visit. A session running now, one whose directory is gone, one on a hidden world and one older than 7 days are not listed, and a closed session's record past 7 days is deleted on the next run. A session the world manifest declares comes back as the manifest builds it. A name on two servers takes the newest; `<server>/<session>` picks one |
| `tmx ensure hub` | build/repair the set without attaching |
| `tmx goto <world> <session>` | land on ONE named session in another world (what `Prefix+f` uses to route) |
| `tmx goto <host>@<server>/<session>[:<window>]` | attach to a fleet session on another machine: a `fleet-sessions` or agent-panel row target, over the one ssh path in `.local/lib/fleet-hosts.sh`. Inside tmux this client detaches and the ssh attach takes its terminal, so the worker's tmux never nests in a pane. A host not in the fleet roster is refused before anything dials |
| `tmx ssh <host>` | **a login shell on a fleet machine**, over the one ssh path in `.local/lib/fleet-hosts.sh`. Prefix+P lists each fleet host as `<host>  (fleet ssh)`; Enter opens a session named after the host on the current world (hub outside tmux), in `$HOME`, whose one window is this login. The session ends with the login; a failed ssh shows its exit code and waits for Enter. A session of that name that is not a fleet ssh (no `@tmx_ssh`) is left alone, with a message |
| `tmx client` | `<server> <client>` of the terminal you typed in last, for `display-popup -c` from outside tmux |
| `tmx popup <cmd>` | run `<cmd>` in a popup on that terminal and focus it (what the Super+A agents keys use) |

**From the desktop, a hop drives your terminal.** `goto`, `hop` and `open` run with no `$TMUX` and no tty (a Hyprland key, a waybar click, `agent-panel` from the pin) move the terminal you typed in last (`tmx client`) to the target and focus its window on Hyprland, instead of attaching inside a new window. With a tty they attach right where they stand, and with no terminal attached anywhere they open one kitty on the target.

**Keys in a hopped worker session run at home.** After `tmx goto <host>@<server>/<session>` the attached tmux is the worker's, so its world keys (`N`, `C-n`, `P`, `L`, `C-h`, `H`, `i`, `f`) are handed to this machine: the worker records the verb under a token `land` put in the client's environment (`TMX_HOP_TOKEN`) and detaches the client with rc 75, `land` reads it back with `tmx hop-take`, attaches to the place the hop left and runs the verb in that client. `goto` is not handed over (it is muxpoon's, and its sessions are the worker's), `Prefix+d` still returns, and a worker without `/proc` acts on its own worlds as before. A request is run only if it is one of the key verbs.

**Resume vs root.** `C-h` resumes: it attaches to the most recently used session of the other world that is *not* its landing page, and a session restores its own active window, so flipping between two pieces of work is one key. `C-n` roots: it puts hub's landing page, today's note, back on screen. `N` only goes there: the notes editor keeps whatever note was open, and comes back if it had exited. `tmx root <world>` is the world's first booted entry; `tmx root <world> <session>` is that session's page.

**`Prefix+P` is the only view that crosses the server boundary.** `Prefix+w` is server-scoped by construction. Seeing hub and lab *together* has to be assembled from outside both, which is what `tmx pick` does. It opens collapsed, one row per world and one row for the stranded sessions after them:

```
+ hub  2 sessions  2 need you
+ lab  23 sessions  10 need you
  work  not running
+ STRANDED  1  no agent, no manifest
```

Enter or a click on any row goes there: a world resumes where you were on it (starting it if it is down), a session or window opens on that row. Tab or a right-click on a `+` row opens it in place, and again on its `-` row closes it. STRANDED is a group, not a place, so Enter folds it too. Typing shows every row, open or not, so `needs` or `stranded` filters across all worlds. An open world:

```
- hub  2 sessions  2 need you
  dotfiles      ~/.dotfiles            10 win  zsh x8, claude x2
       2  main             NEEDS    1m rebind-tmux-project-keys
      11* main             WORKING  0m tmux-world-picker
  hub           ~/.notes                2 win  nvim, hub
       1* master           nvim        2026-11-06.md (~/.notes/journal/daily)
```

A **fleet worker** shows as one more world per server, `razer-laptop@lab  3 agents  (fleet worker)`, with a row per agent on it (`<session>:<window>`, state, idle time, topic), read from the same fleet state document, so the picker dials nothing. Enter on a session row runs `tmx goto <host>@<server>/<session>:<window>`; Enter on the world row attaches its most recent session. Either way this client detaches and the ssh attach takes the terminal, so the worker's tmux never nests in a pane and its own prefix and keys work as they do there. Detaching on the worker (`Prefix+d`) lands you back on the local session and window you came from; so does a dropped link or a session that is gone, after Enter on the error it prints.

A **stranded** row is a session with no agent in the fleet state that no manifest declares, or a live server with no manifest. Nothing will come back for those, so a stranded session shows only under `STRANDED`. `wt gc` closes one that is a worktree's idle prompt after a day; close any other by hand once you have looked at it. A session newer than the fleet state is not stranded yet.

A **session** row with one agent window reads as its state, idle time and task; the state comes from the fleet state document, never recomputed here. Any other session row says where it is and what is running in it, both derived, so an ad-hoc session is described as well as a declared one and no manifest has to be kept in sync. A session with one window has no window row. A **window** row carries the branch, then the agent's state or the command, then the pane title, which is where a program puts its context: claude windows read as their task, nvim windows as their file. Rows stop at 80 columns.

| symptom | cause | fix |
|---|---|---|
| `fleet state is old` at the bottom, no states or stranded marks | the fleet state is over 5 minutes old, or its last pass could not read agent-panel, so every agent would look stranded | `systemctl --user status fleet-state.service`, then `fleet-sessions tick` on the fleet lease holder (`fleet-lease status`); elsewhere it skips |
| `Prefix+P` takes seconds to open on a loaded machine | `tmx rows` forking per session or window: at load 60+ each fork costs milliseconds, and lab holds thirty sessions | it asks each world three things whatever it holds (`tests/integ/tmx_rows_cost.bats`); `time tmx rows` is about 0.25s at load 66 |

**No preview pane, deliberately.** A preview only describes the row under the cursor, so with hundreds of windows you would arrow through the list to find out what is in it. The list answers "what is this" itself, and starting collapsed is what keeps it short.

`tmx rows` is the data behind it, split out from the fzf call so it is assertable without a terminal (`tests/ui/servers_isolation.bats`); `tmx tree-rows` and `tmx tree-enter` are the collapse and open steps fzf calls (`tests/integ/tmx_pick_tree.bats`).

One limit worth knowing: the manifest is whitespace-delimited, so a session directory
containing a space cannot be expressed there (such a line is skipped).

### Worlds

| Server | Sessions | Lands on |
|---|---|---|
| `hub` - personal | **hub** (+ window `board`: hub, and window `shepherd`, the fleet lead's pass, which `fleet-shepherd run` owns and replaces in place), dotfiles, home-config, platform and unity-core-playground (on demand): main checkouts only | today's daily note |
| `lab` - agents | every worktree session, `<repo>-agent-N`, started by hand or by `fleet-dispatch` | no landing page: root resumes the last worktree session |
| `work` - client work | declared in the private overlay | that client's project index |

Declared in `../../.config/tmux-servers/<name>.conf`, one
`<name> <dir> [startup command...]` per line. **The first entry is the landing
session** (an on-demand `?name` never is): `tmx hop hub` attaches straight to it, so you arrive in today's note
rather than a bare shell.

A name written `?name` is **on demand**: `ensure` does not boot it, so closing it sticks
instead of coming back on the next hop in. It is still declared, so `Prefix+f` on its
directory still routes to this world, and `Prefix+f` or `tmx goto <world> <name>` start it. `ensure` reports it as
`N on demand`. Never mark the landing entry.

Worlds are **discovered** from that directory rather than hardcoded, so dropping in a
`<name>.conf` creates a world with no code change - which is what makes a per-client
world a config edit. `hub` and `lab` are seeded first so the picker order stays stable,
and are offered even when their manifest is absent. `work.conf` lives in
`.dotfiles-private`, because client names and repo layouts do not belong on public
GitHub; `stow --no-folding` links files individually, so it lands in the same
`~/.config/tmux-servers/` directory.

**A manifest is identical on every machine.** An entry whose directory does not exist
is **skipped**, and the count is reported (`3 created, 0 already up, 1 skipped (no
dir)`), so each host materialises only the sessions it actually has: `home-config` and
`platform` are Linux-only, a client repo only exists on that client's machine. This
replaced a `$HOME`
fallback that created a junk session rooted at home on every machine lacking the repo
- which is why a `home-config` window used to open on the Mac. Skipping still never
costs you the rest of the manifest, and the reported count is what keeps a mistyped
path from vanishing silently.

#### Which world a directory belongs to

The manifests are also the **routing table**, and `tmux-world` (`fleet/src/tmx/worlds.rs`) is the one reader every opener calls. Which world gets what, how to add a repo, and the list of openers: [`.config/tmux-servers/README.md`](../../.config/tmux-servers/README.md). Pick a directory and you land in its world, hopping servers if that is where it lives:

| Picked | Goes to | Because |
|---|---|---|
| `~/.dotfiles` | `hub`, session `dotfiles` | hub.conf declares it |
| `~/dev/bnb/games/engine/unity-core-playground` | `hub`, session `unity-core-playground` | hub.conf declares it (`?`, on demand) |
| `~/.worktrees/dotfiles-agent-3` | `lab`, session `dotfiles-agent-3` | a linked worktree goes to the `@agents` world, under its own name, whoever started it |
| `~/.notes` | `hub`, session **`hub`** | the manifest's name wins over the basename |
| `~/dev/other-repo` | `hub`, session `other-repo` | no entry names it, so the bare `@repos` takes it |

Before this the picker ran plain `tmux`, which follows `$TMUX`, so it created the
session on whatever socket happened to enclose it - `Prefix+f` on
`~/dev/bnb/platform` from `hub` built a **second** `platform` beside lab's. Same
directory, two worlds, and nothing looked wrong from either side.

`wt new` (`Prefix+F`) creates its session on the agent world (lab), inside tmux or out, and you hop there: every worktree session is on lab and only main checkouts are in hub. A worktree is in no manifest, so when the picker hops to one that has no session yet it creates the session on lab first, or on the server where its session already lives; `tmx land` would otherwise fall back to the world's last session.

The hop is handed to `tmx goto <world> <session>`, which is `hop`/`root`'s sibling:
"take me to THIS session, wherever it lives". It goes through `_enter` like every
other hop. Crossing
worlds from inside a popup is not new - `Prefix+P` does it too.

`tmux-world route <dir>` prints the decision (`hub dotfiles`, or `here <name>` when nothing
claims it) without touching a server, which is how it is tested.

The startup command is delivered with `send-keys` rather than as a
`new-session <cmd>` argument, so quitting the editor drops you into a normal shell
instead of destroying the session. Its target must be `"$name:"` - the `=` exact-
match prefix is valid only for SESSION targets, and against a pane target tmux
fails with "can't find pane", which silently no-ops every startup command.

`tmx ensure` creates only what is **missing**, keyed on session name - never
renames, moves or kills - so it is both the boot path and the repair path.

`Prefix+w` needs no configuration to respect this: `choose-tree` is server-scoped
by construction and can only ever list the sessions of the server its client is
attached to. That is the entire mechanism behind "completely different lists".

Reaching outside the current world is not lost, it just moves keys: `Prefix+f`
(`sessionizer.sh`) sees every repo and worktree on the machine, whatever world
they belong to - and it **routes by manifest**, hopping servers if that is where the
directory lives. See "Which world a directory belongs to".

Two things verified, both load-bearing:

- Inside a `-L foo` session `$TMUX` is set, so a bare `tmux ls` reports **foo's**
  sessions. A script that shells out to plain `tmux` follows the enclosing server
  with no `-L` of its own.
- tmux has **no** cross-server `switch-client` (it is session-scoped). The hop is
  `detach-client -E`, which runs a command after the client detaches so the
  detach+attach reads as one motion. `new-session -A` makes each binding double as
  the boot path. A tmx move to the server you are already on is a plain
  `switch-client` instead, because a re-attach is a new client and a new client has no
  last session. `Prefix+L` is `tmx back`: the last place this terminal was, session and
  window, on any world. Stock `switch-client -l` cannot be it, since it is per server and
  ignores a window jump within one session (the agent panel's). Hooks in `.tmux.conf`
  (`client-attached`, `client-session-changed`, `session-window-changed`, index 1) run
  `tmx mark` on every arrival, whatever moved you, and it keeps the place now and the one
  before per client tty in `~/.local/state/tmx/places/`. Marks run one at a time under a
  `flock` on that directory's `.lock` (the Brewfile installs `flock` on the Mac), and a mark
  records only a client that is still on that window, so a hook that runs late on the world
  you just left cannot make it "now" again; a window left before its hook ran is skipped.

**tmux cannot move a live session between servers** - there is no `move-session -L`.
Putting an existing session on another server means recreating it there.

The bare `tmux` command is a zsh **function** (not an alias) that redirects to the
`hub` server only when called with no args from outside tmux - see `.zshrc`. An
alias would append `-L hub` to every call, including from inside `lab`, where
`-L` overrides `$TMUX`.

#### When a world's server dies

Every pane on it gets SIGHUP, so every conversation there stops. `fleet-dispatch record` keeps the map each minute and pages `tmux <server> server died`. Run `fleet-dispatch restore --dry-run` to see the list, then `fleet-dispatch restore`, which brings the world back and reopens each conversation as a window of its old session, in its last permission mode. What it skips and why: `fleet-dispatch` skill, "A world server died".

| symptom | cause | fix |
|---|---|---|
| A whole server dies with SIGSEGV, `coredumpctl` shows `mode_tree_draw` | tmux 3.8 frees the pane under an in-pane prompt: `x y` in `Prefix+w` on the window it was opened from, or `t` then `X y` with that window tagged (tmux issue 5728) | run the patched package, `.local/src/tmux/patched/README.md`; a server is safe only once it has restarted on it |
| `fleet-dispatch restore` says `no lost server on record` | the server held no conversation at its last record, or a restore already finished (`<server>.restored.json` in `~/.agent/dispatch/panes/`) | one conversation: `fleet-dispatch start --resume`, with its id from `sessions list` |
| A restored window sits on a mode other than the one it died in | the mode comes from the transcript's last `permissionMode`, so a change with no turn after it is not seen | shift-tab in the window |

#### The ssh agent in a world's panes

On a host with the systemd agent (`.config/environment.d/ssh-agent.conf`), `.tmux.conf` pins `SSH_AUTH_SOCK` to `$XDG_RUNTIME_DIR/ssh-agent.socket` and takes the agent variables out of `update-environment`, so a client that makes or attaches a session cannot change which agent its panes see. A forwarded agent from an ssh login does not reach a pane there; the host's agent does. To use another agent in one session, `tmux set-environment -t <session> SSH_AUTH_SOCK <socket>`: a reload clears only the `-SSH_AUTH_SOCK` marker, never a value. `tests/ui/ssh_agent_env.bats` checks it.

| symptom | cause | fix |
|---|---|---|
| An agent session's `ssh -o BatchMode=yes mac-mini true` (or a `git@github.com` fetch) fails with `Permission denied (publickey)` after `Server accepts key`, and `echo $SSH_AUTH_SOCK` is empty | the session's tmux env holds `-SSH_AUTH_SOCK` (`tmux show-environment -t <session> SSH_AUTH_SOCK`), left by an ssh login with no forwarded agent under a config older than the pin, so panes start with no agent and the passphrase key cannot sign (ar-7992) | `tmx reload` clears the marker on every world; a pane started before that keeps its env, so restart its program or open a new window |

## Projects and worktrees (`Prefix+f`)

`sessionizer.sh` builds its rows from three sources, in this order, deduped:

| Source | What it contributes | Why it cannot be dropped |
|---|---|---|
| git repos under `SESSIONIZER_ROOTS` | every repo `SESSIONIZER_DEPTH` deep, **except** one its enclosing repo declares in `.gitmodules`, unless that section sets `tmux-picker = true` | the actual projects. A declared submodule (`.local/src/gungan`) is a dependency pinned to somebody else's commit; an undeclared nested repo is a checkout parked there to work in. `tmux-picker = true` is for a submodule that is its own project (`.local/src/android-suite`); a manifest line would list it too, but `ensure` recreates manifest sessions on every hop |
| `.config/tmux-servers/*.conf` | every directory a manifest declares, if it exists here | a declared directory can sit *inside* a repo (`~/.notes/lab` is a subdirectory of the `~/.notes` repo), so no repo walk can produce it |
| `$WT_ROOT` (`~/.worktrees`) | directories whose `.git` is a **file** | a linked worktree's `.git` is a file where a main checkout's is a directory. That test both finds worktrees and rejects whatever else got parked there |

The picker runs fzf with `--tiebreak=index`, so that order survives a search: on an equal match a repo ranks ahead of its own worktrees (`unity-core-playground` above its 27 `~/.worktrees/unity-core-playground-*`), and a query that names the worktree still scores it higher.

It used to be **every** directory to depth 4 under the roots: 1521 rows on the Mac, 1048 of
them inside `~/.dotfiles` alone, and not one worktree. The volume was the least of it. A
session name is the **basename** (`panel_session_name`), so 20+ names repeated - `src` x12,
`docs` x12, `dotfiles` x5 - and picking `~/.agent/plans/dotfiles` opened a session called
`dotfiles` that was not the dotfiles repo.

`~/.agent` is not a root at all: it is the agent runtime axis, one directory per project per
axis, so it contributed several colliding rows for every project it had ever seen.

An **arbitrary** directory can be passed to `sessionizer.sh` as an argument; it is only the
*list* that is opinionated.

`SESSIONIZER_DEPTH` bounds how far below a root a repo may sit. The walk looks for `.git` one
level deeper than that, and the `.git` clause comes first in the `find` expression so that
`.git` being in `SESSIONIZER_PRUNE` - where it has to stay, to keep the descent out of it -
cannot swallow the very thing being searched for.

### Why a nested repo is a row

Nesting is not depth, it is **ownership**, and only `.gitmodules` records it.
`~/dev/bnb/games/engine` is a repo holding `unity-core`, `unity-core-harness` and
`unity-core-playground` as gitlinks with **no `.gitmodules` at all**, each sitting on its own
feature branch. Listing only the outermost repo hid all three behind `engine`, on every
machine, and the picker gave no sign it had done so.

Excluding them by *position* was never the intent - excluding **dependencies** was. So the
rule asks the enclosing repo whether it declares the thing, and everything vendored is
excluded one step earlier by `SESSIONIZER_PRUNE`, which is why `vendor` and `.claude` are in
that list beside `node_modules`: they hold real checkouts (`tests/vendor/bats-core`, the seven
hash-named worktrees under `platform/.claude/worktrees/`) that no one opens a session on.

A directory with **no** `.git` is still not a row, whatever it holds - `~/dev/adb-mcp` has to
be `git init`-ed or declared in a manifest.

## Worktrees (`Prefix+F`, `Prefix+X`, `wt`)

**The worktree is the unit of work.** `Prefix+F` cuts a fresh worktree off the repo the
current pane is sitting in and drops you into a tmux session rooted there. A second agent
therefore never shares the first one's checkout, branch or dirty status - which is what one
session with seven windows all named `main` actually was.

**One key, one action.** `Prefix+F` opens no picker and asks nothing: the repo is the one
the current pane is in, and the slot is the lowest one that is free or idle. Idle means the
same thing `reap` means by eligible - clean, landed, no session and no pane inside it - so a
worktree whose session was killed without `wt done` is reset onto the trunk in place (its
ignored build caches kept) instead of pushing the next agent one number higher. The slot
number is reused but the branch name never is: each cut starts on `agent-N-<UTC stamp>`, so a
push never meets a stale `origin/agent-N` that GitHub kept after its PR merged or closed
(ar-1121), and a leftover branch never pins a slot.

`Prefix+f` **does** list worktrees, which reverses the original call that "a worktree is
somewhere you are sent, not somewhere you go looking". Being sent covers the first minute of
a worktree's life; coming back to one an hour later, from another session, needs a list, and
the only way to get there was to remember the path. `$WT_ROOT` only - a worktree parked
somewhere else is not something to advertise as a session.

`agent-N` is **not** a persistent workspace slot. It is the Nth worktree alive right now:
allocated by `new`, freed by `reap` or by going idle, and the number is reused once it is free. Nothing else
had to learn a new concept for this, because the layout keeps the basename as the identity:

```
~/.worktrees/<repo>-agent-N     directory basename
           == <repo>-agent-N    tmux session name       panel-lib.sh:panel_session_name
           -> project <repo>    agent-panel             project_map::project_for_path
           -> label   N:<win>   agent-panel row label   render.rs:short_target
```

So `Prefix+g` and `Prefix+w` both show live worktrees the moment they exist. Nesting
them under `~/.worktrees/<repo>/` would make the basename `agent-N`, losing the repo and
breaking all three at once.

| verb | what |
|---|---|
| `wt new [-c <dir>]` | take the next agent-N of `<dir>`'s repo and land in its session at once; the fetch and checkout run visibly in that session's first pane. Numbers have no ceiling: with none idle it cuts the lowest free one. A failure exits 1 |
| `wt done [<name>]` | **the cleanup**: kill the session and reap the worktree, in one go |
| `wt reap [<path>]` | remove ONE worktree - only if clean, landed and with no live session |
| `wt revive <path> [--branch <b>]` | put a reaped worktree back at its old path, on its branch when it is still here or on origin, else a new branch off the trunk, so `claude --resume` finds its conversation there (agent-ask reopen); refuses a path or session name another tree holds now |
| `wt archive <path\|name>` | save a `held` tree (a bare name is the tree of that name under `$WT_ROOT`) to a verified bundle under `~/.agent/archive/worktrees/<repo>/` (it stays on this machine: the agent store's `.gitignore` keeps bundles out of its git, whose backup refuses a file over 100 MB), its uncommitted work (untracked files too, ignored ones not) as one WIP commit, then remove it; refuses a landed, claimed or not-a-worktree tree, a submodule holding work of its own, and a nested git repo that is no submodule (its bundle would save only a bare gitlink); exits 1 on a slot missing from a root that is there, which `fleet-dispatch reap` reads as final (2 when the root is missing too); keeps a tree whose bundle records a complete history in a repo with remote refs (HEAD shares no commit with any remote, a foreign history) |
| `wt revive <file.bundle>` | put an archived tree back at its old path, on its branch at the archived commit, with its uncommitted work back in the files; the bundle stays |
| `wt bundle-state <file.bundle>` | whether an archived bundle holds work that is not landed: prints `landed`, or `unlanded<TAB><what><TAB><branch>` (exit 1; what is n commits, uncommitted work, or both), or `unknown<TAB><why>` (exit 2). Landed means every commit is on a remote, in the trunk, or in the head of a merged PR (a squash merge leaves the commits unmerged), and the bundle holds no uncommitted files. Reads the bundle into a throwaway ref and removes it; the `gc` runner prunes only bundles that print `landed` |
| `wt gc [<repo>] [-n] [--tsv]` | reap everything eligible and **name** what it kept, one state word per tree (below) and the reason. `--tsv` prints `state action name path reason` per tree and no total. An orphan daemon (binary in the tree's Library/, parent gone, no Unity editor open) does not hold a tree: it is ended and its pid named |
| `wt orphans [-n]` | end every orphan: a Unity project's daemons after a crashed or killed editor (`gamedev-mcp-server`, main checkout and clones included), and whatever a closed tmux pane left running in its `tmux-spawn-*.scope` (a bats suite, Playwright chrome), sparing tmux servers, the `run-shell` jobs of a live server in the scope, and `rbw-agent`, and skipping a server that does not answer; it names each by pid, and the `orphan-gc` runner runs it every 15 minutes on every node. It is `agent-core wt orphans` (`fleet/src/wt/orphans.rs`) |
| `wt --list` | every worktree on the machine, TSV |
| `wt` (no verb) | an fzf picker over that list. Typed, not bound to a key. |

**Worktree states.** `wt gc` gives every entry under `~/.worktrees` one state word from `agent-core wt state`, which runs the same two checks as `agent-core wt reap-reason` each pass and stores nothing. `agent-core wt gc-states` (`GC_STATES` in `.local/src/fleet/src/wt/state.rs`) lists the same words, and `tests/unit/worktree/*.bats` fails when this table and that list differ.

| state | what it is | gc does | left by |
|---|---|---|---|
| `landed` | clean, its work merged into the trunk or HEAD on a live remote branch (gc and reap run `git fetch --all --prune` first, and a failed fetch keeps that repo's pushed-only trees held), or in or past the head of a PR its forge (GitHub, or Forgejo for a Forgejo-canonical repo) reports merged, with only clean merges since (a validate tree cut from a PR head that took more commits before the merge is in it), nobody in it | reaps it; if the reap refuses, keeps it with that reason | the reap |
| `husk` | no `.git`, only caches a tool rewrote after the tree was removed | reaps it | the reap |
| `claimed` | a live session (other than an idle prompt, below), pane, Unity editor or process is in it, or another tool holds a git lock on it (a runner that reuses one tree every pass), or a running agent-queue item on this host (its `host:` is this machine's, or empty) has its open PR checked out in it, by branch, upstream or head commit (so a second checkout, which nothing sits in between commands, lasts until the PR merges, ar-11305) or names its session (so a crash that kills tmux does not free it before restore; a review item frees it, since its PR head is pushed and its lander works in `gh pr checkout`; an item on another fleet host names that host's slot of the same name, ar-9173); the reason names its unlanded work, or what is in it when the work has landed | keeps it | the session ends, that tool unlocks it, or the item closes |
| `held` | nobody in it, and its work is not landed: dirty, unpushed, unmerged with no upstream, a submodule worktree lives off it, or `git status` fails there (a broken submodule `.git`) | keeps it and names it every night; a dispatched run whose session is gone is archived by `fleet-dispatch reap` once its item leaves running and waiting (a review item's tree is tried once per run); once it has gone `HOLD_DAYS` (7) unchanged the `gc` runner's `worktree-gc` step runs `wt archive` on it, up to `WORKTREE_CAP` a night (it keeps a tree whose bundle holds a foreign history, listed as `archive kept`) | `wt archive` (`wt revive <bundle>` restores it), or the human |
| `not-a-worktree` | a symlink, a main checkout, a dir with no `.git` holding more than caches, or a `.git` git cannot resolve | skips it, and does not count it as held | the human |

An idle prompt is not a claim. `wt new --detach` opens a session at a prompt, and an agent that works in the tree from its own window never closes it. `gc` closes a worktree's session through `tmux-close` when every pane is dead or a shell with no child, no client is attached, nothing was typed, printed or attached for a day (`IDLE_SECS` in `wt/state.rs`), and neither a running queue item nor a park names it. Then it judges the tree again: landed work is reaped, unlanded work is `held`. `wt gc -n` lists these as `would close`.

Three shapes are not work, so they never make a tree `held`: a submodule left on an older commit its remote has, a submodule cloned but never checked out whose commit its remote has (a recycle checks it out), and srt placeholders, the empty files (`.profile`, `.mcp.json`, `.idea` ...) that srt (sandbox-runtime) makes as bwrap mount points and leaves behind when it dies uncleanly. The placeholder names are read from srt's own package; `reap` and a recycle delete placeholders before git removes or switches the tree.

A plain file in `~/.worktrees` is not listed at all. `wt new` creates a tree (or recycles an idle agent-N in place) and its session claims it at once, so `created` and `recycled` are moments, not states gc can see. The picker and `wt --list` still show their own work column (`dirty`, `unlanded`, `reapable`), not these words.

`wt reap` is the only code that removes a landed tree: `done`, `gc`, wind-down and the WorktreeRemove hook (`worktree-remove.sh`) all call it, so a refusal means the same thing everywhere. `wt archive` is the only code that removes a held one, and only once its bundle verifies. After its pass `gc` deletes, with `git branch -d`, the merged `agent-N*` and `worktree-agent-*` branches that no worktree has checked out, and lists them under `branches:`. The `gc` runner deletes a bundle older than `ARCHIVE_KEEP_DAYS` only when `wt bundle-state` says `landed`; a bundle with unlanded commits stays and is one row in the morning briefing.

**Reaping is the load-bearing half.** Cheap creation with no reaper is how
`~/dev/bnb/platform` reached 35 worktrees. `reap` refuses - with the reason, and there is no
`--force` - when the tree is dirty, when commits are unpushed, when the path is a main
checkout, or when a tmux session for it is still live. "Clean and pushed" is a snapshot, not
a promise: an agent working detached is clean-and-pushed for a moment after every push, so
the live-session rule is what stops a `gc` deleting a worktree mid-turn.

**A slot is git-locked from `new` until `reap`.** The policy above binds only callers that ask it, so git itself enforces the rest: it refuses `remove`, `remove --force` and `move` on a slot from any harness, hook or script, and the lock reason says to use `wt done` or `wt reap`. `reap` unlocks only after its policy passes, and only its own lock: a tree another tool has git-locked is claimed, and reap refuses it. agent-land is one such tool: it locks the linked worktree it lands in (reason `agent-land pid <pid>: #<N> is landing in it`) and unlocks on exit, so a hand `git worktree remove` of a tree with a landing in it refuses too (ar-9822); a lock naming a pid that is gone reads as no lock, so reap still clears one a killed run left. A slot with no lock is one cut before this rule, and it gets one the next time `new` hands it out. `rm -rf` and `remove -f -f` still get past it, so do neither; `prune` skips a locked entry, and the next `new` drops one whose directory is gone and whose session is not live.

**Tearing one down is `Prefix+X`, and it works from inside the session it is killing.** That
sounds impossible - `tmux kill-session` takes your own shell with it, so any `wt reap` you
chain after it never runs. The trick is to hand the job to something that outlives you: the
tmux SERVER is a persistent daemon, and `run-shell -b` is its queue. `wt done` schedules
`kill-session; wt reap` there and returns immediately.

The refusal happens FIRST, in your terminal, while there is still a terminal to print it to.
A worktree holding uncommitted or unpushed work is refused before anything is killed. The
deferred reap then re-runs the FULL policy, live-session rule included - which passes
honestly, because the session it would have objected to is the one just killed. Nothing is
waived. Its outcome lands in `~/.agent/wt/done.log`, since by then there is nowhere else to
print it.

Run from a Claude session in its own worktree session, `wt done` does not schedule the kill
itself: it arms the wind-down below (`wind-down arm --session`), because a timed kill
lands mid-turn, before that session's Stop hooks have run. The Stop pipeline fires it last
and the outcome lands in `~/.agent/spin-down/fire.log`. A pane in another session, the
keybinding and a plain shell take the timed kill above.

`wind-down` closes the loop: `arm` records the worktree in its sentinel, and `fire` runs
`wt reap` **after** the kill, in the same backgrounded chain. Before the kill it would always
refuse, correctly.

### What `Prefix+F` does, and what each step costs

Measured on unity-core-playground (5k files in the main tree; `External/asset-library` is 150,185 files, 28,242 of them LFS; `External/unity-core` has no LFS), 2026-10-21 to 2026-10-24. The binding runs `wt new` with `run-shell -b` and discards its output, so until step 4 the status line is the only feedback.

| # | step | where | cost |
|---|---|---|---|
| 1 | resolve the repo; `agent-core wt slot-candidates` lists the idle cut agent-N trees (the slow scan, before any lock), then take `~/.local/state/wt/new-<repo>.lock` | background | dotfiles, 56 slots at load 15: 14s |
| 2 | `wt: finding a free <repo> slot...` | status line | instant |
| 3 | `agent-core wt next-slot`: take the first listed tree nobody occupies now (session, claim, pane), else the lowest free number; claim it (`slot-<name>.claim`, held to exit) and let the repo lock go, so the next `wt new` of the repo picks while this one fetches | background | 1.6s under the lock (was 34s with the scan under it, ar-11782) |
| 4 | `wt: recycle\|fresh <name>, opening it`, create the session, switch to it | status line, then the new session | instant |
| 5 | `git fetch origin` on the main checkout | the new session's first pane | 2.8s, network |
| 6 | `git switch -c agent-N-<stamp> origin/<trunk>` in the worktree | pane | 0.2s |
| 7 | copy each moved submodule's new commit from the main checkout into `refs/wt/main` | pane | 8 to 54ms (unity-core over the network was 1079ms, #474) |
| 8 | `GIT_LFS_SKIP_SMUDGE=1 git submodule update --recursive` | pane | no network when step 7 found the commit |
| 9 | `git lfs checkout -- <changed files>` in submodules that moved | pane | 0.07s for a real LFS file (a bare `lfs checkout` scanned the whole tree: 20s+, #456 #460) |
| 10 | delete the old merged branch, `wt: ready.` | pane | instant |

Steps 5 to 10 are `wt_prepare`/`agent-core wt recycle`; a fresh slot replaces 6 to 9 with `git worktree add`. Before these fixes a recycle took 30s or more, nearly all of it step 9; the last full trace measured 7.6s with step 8 at 3.1s, which #474 then removed.

The git and git-lfs behaviour these steps are built around, none of it obvious:

- `git lfs checkout` with no paths walks every file in the tree, even when nothing changed. Given paths, it touches only those. Which files to pass comes from `git diff --name-only <old> HEAD` in each submodule, with the HEADs snapshotted before `submodule update`.
- `git submodule update` counts a commit as present only when a ref reaches it (`rev-list <commit> --not --all`); having the object in the store is not enough. A local fetch into `FETCH_HEAD` changes nothing; it has to land on a ref.
- That ref is `refs/wt/main` and never `refs/remotes/*`, because `agent-core wt submodule-pushed` reads "on a remote ref" as "pushed", and a commit borrowed from the main checkout is not known to be pushed.
- Every worktree has its own submodule object store (agent-1: 88 MB unity-core, 48 MB asset-library). Sharing one through `objects/info/alternates` would be faster still, but a `gc` in the main checkout could then delete objects the worktrees depend on, so step 7 copies instead.
- In step 3 a slot with a live tmux session is skipped by asking tmux (45ms) before the git work check (~1s a slot, `git status` across the 150k-file submodule). With agent-1 to 9 live, that ordering was the whole silent wait.

#### Troubleshooting

| symptom | cause | fix |
|---|---|---|
| Nothing on screen for seconds after `Prefix+F` | step 3 doing git work on busy slots | fixed in #463; if it comes back, time `agent-core wt next-slot` (below) |
| fleet-dispatch: `fleet-hosts: <worker> did not finish in 90s \| worktree: could not open a session on <worker>`, with the worker answering ssh | the slot scan read the whole PR store (11 MB) once per held tree, so a remote `wt new` passed dispatch's 90s ssh deadline under load (hp-victus when quiet: those reads were 13.6s of a 28s `wt new`); then each held tree still read its branch's PRs and walked all 16,796 merged heads, 0.65s a tree and starts of 85 to 148s (2026-12-15) | fixed in ar-9172: one store read per scan (`agent-core wt scan-warm`, into the scan file `WT_SCAN_FILE` names), and in ar-9795: one walk of those heads per scan, so a tree with unmerged work is ruled out in 10ms with no branch read (`wt_head_pass_fails`); if it comes back, time `agent-core wt next-slot` on the worker (below) |
| A local `wt new` runs for hours in `git rev-list --ignore-missing --stdin --not --remotes`, its `git fetch --filter=blob:none --stdin` children changing every second; fleet-dispatch's timed passes all read NOOP "another pass is running" | a walk over the store's merged PR heads ran without `GIT_NO_LAZY_FETCH=1`, so a blob:none clone (unity-core-playground, platform) fetched each missing head from GitHub one at a time, and the kick waiting on that `wt new` held the pass lock (ar-9889) | fixed by `walk_heads` (`.local/src/fleet/src/wt/merged.rs`), the one walk over merged heads; a stuck one is safe to stop (`systemctl --user stop <its run-*.scope>`), its lock is a pid link |
| Pane sits on `fetching and checking out...` for 20s or more | bare `git lfs checkout` over asset-library | fixed in #456 and #460 |
| `git: 'credential-osxkeychain' is not a git command` (4 times) | the macOS keychain helper set for every OS in `.gitconfig`, and again per host in the private `private.inc` | fixed in #465 and the private repo's #222; the helper is now a no-op off macOS |
| `Pseudo-terminal will not be allocated because stdin is not a terminal.` | `RequestTTY yes` under `Host *` in `~/.ssh/config`; printed once per git-over-ssh connection | harmless and adds no time; still open |
| A wt LFS test passes locally but fails in CI | GitHub runners ship `/etc/gitconfig` with `filter.lfs.process`, which outranks a test's stubbed `filter.lfs.smudge` | the test sandbox sets `GIT_CONFIG_NOSYSTEM=1` (`tests/helpers/sandbox.bash`) |
| `wt new` fails: `already preparing a worktree for <repo>` (fleet-dispatch kick log) | starts queued on the repo lock past `WT_LOCK_WAIT` (300s): the whole slot scan ran under it, a `tmux has-session` per slot per server plus the work check, 34s on dotfiles at load 20 | fixed in ar-11782: the scan (`agent-core wt slot-candidates`) runs before the lock and only the occupied check runs under it; if it comes back, time both halves (below) |
| `wt new` fails: `'<path>' is a missing but already registered worktree` | a reap killed inside `git worktree remove` (after its unlock) left the registration with no directory; orphan-gc did it by counting a live tmux server's `run-shell` jobs as a closed pane's leftovers | fixed in ar-5133: orphans spares a server's jobs, and `agent-core wt next-slot` drops an unlocked entry too; by hand, `git -C <main checkout> worktree prune` |
| `wt new` on a worker or the workstation: `Permission denied (publickey)`, `fetch failed; cutting off the local trunk` or `could not fetch <sha> from promisor remote` | wt ran over ssh with no agent holding the GitHub key; a fetch, a submodule clone, or a checkout in a blob:none partial clone (which fetches the blobs it lacks) went to `git@github.com` | every network git call and every checkout in wt's lib (`worktree-*.sh`) runs under `host_creds` (gh's token over HTTPS, the bot token for Forgejo); a new call that can reach a remote goes through it too (ar-3218: #4522, and the checkout fix) |

#### Measuring it again

Run these from the repo's main checkout. The slot search is read-only:

```bash
bash -c 'source ~/.dotfiles/.local/src/tmux/worktree.sh
main=$(main_checkout .); repo=$(panel_session_name "$main")
s=$(date +%s%3N); c=$(agent-core wt slot-candidates "$repo" "$main"); echo "scan $(( $(date +%s%3N)-s ))ms"
s=$(date +%s%3N); agent-core wt next-slot "$repo" "$main" -- $c; echo "under the lock $(( $(date +%s%3N)-s ))ms"'
```

The slow half, with a timestamp on every command. This really recycles the slot you name, so pick an idle one (`agent-core wt next-slot` says which):

```bash
bash -c 'source ~/.dotfiles/.local/src/tmux/worktree.sh
exec 9>/tmp/prepare.log; BASH_XTRACEFD=9; PS4="+\${EPOCHREALTIME} "; set -x
wt_prepare "$PWD" ~/.worktrees/<repo>-agent-N N recycle'
awk '{t=substr($1,2); if (p!="") printf "%7.2fs  %s\n", t-pt, p; pt=t; $1=""; p=substr($0,1,120)}' /tmp/prepare.log | sort -rn | head
```

Under zsh, write `${c}` rather than `$c` before a colon in a refspec: `$c:r` is a zsh filename modifier and silently mangles `"+$c:refs/..."`.

> **Caveat, dotfiles only.** Stow symlinks point at `~/.dotfiles`
> (`~/.local/src/tmux -> ../../.dotfiles/.local/src/tmux`), so edits made in a *dotfiles*
> worktree are **not deployed**. You are exercising the repo copy, not the live one. Run
> scripts by their path inside the worktree; `wt` on `PATH` is not the one you just edited.

## Scratch (`Prefix+A`)

`Prefix+A` opens one scratch Claude in a full-screen popup: paste into it, ask it things, close it with `Prefix+A` again. It is a real session, `hub:scratch`, so it keeps running while closed and `capture-pane`, agent-panel and the picker see it like any other. It starts in the directory of the pane you pressed from, the first time; after that it is the same scratch until you send it.

`Prefix+F` inside the scratch sends it on: `tmx scratch send` stops the scratch Claude, resumes the same conversation in a new lab session through `fleet-dispatch start --resume <id> --server lab`, closes the scratch, and hops the client there. The lab session is named after Claude's own name for the conversation, with the first four characters of its id appended when lab already has that name. From lab it dispatches, or cuts a worktree when it starts editing. The next `Prefix+A` starts a fresh scratch.

| What you see | Why | What to do |
|---|---|---|
| "the scratch is mid-turn" | send refuses while Claude is working: one transcript would have two writers | wait for the turn to end, press `Prefix+F` again |
| "no Claude is running in the scratch" | the scratch pane is a shell, or Claude has not written its session file yet | start `claude` in it, or wait a moment |
| "send failed, the scratch is back" | `fleet-dispatch start` failed; the scratch resumed the conversation in place | read `fleet-dispatch` logs; by hand, `claude --resume <id>` from the printed id |
| `Prefix+A` detaches your terminal | you attached `hub:scratch` directly, not through the popup, and the close half of the toggle is a detach | attach hub's other sessions, or open the scratch with `Prefix+A` |

`tmx scratch popup` opens it from outside tmux, on the client `tmx client` names, for a desktop key.

## Status Line Integration

`claude-status` runs every 3 seconds to display agent status:
- `!n` = n waiting on you: Home's Needs you figure (`hub-figure needs_headline`: questions, your turn, blocked, to do), the one count the hub, phone and this bar share; `!?` when Home cannot be read. The Prefix y panel lists only the asks and dialogs it can answer, so its header count is smaller
- `~n` = working (n agents)
- `✓n` = idle between turns (n agents). This is the live `activity`, not the delivery `bucket`: a session that is idle here can still be NEEDS or STALLED in `fleet-sessions` (vocabulary: `.local/src/docs/fleet-states.md`)
- a middot followed by n = Claude panes found but none classified
