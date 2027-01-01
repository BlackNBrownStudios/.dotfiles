"""agent_web_walk: agent-web-shot --walk, a signed-in walk that drives agent-web's write controls on a
record it makes itself and says, per control, whether it ran or why not.

The record: one queue item and the story row agent-queue files for it. Only an add the queue pulls goes
in (agent-queue pull_ok, lib/caller.sh); any other is filed on the board, leaving no item to drive. So
the walk adds by who calls it (`agent-panel caller`): the human's add is held behind a far `at:`
(WALK_HOLD), so dispatch never starts it; a session's is `--running --session <its own tmux session>`
with the same hold, pulled as a session's own record, then moved back to queued, where agent-web
draws Return to board (the pipeline's actions) and the hold keeps it. With the session named, agent-queue
records no window (add.rs session), and the move to queued drops the session, so neither the walk's cancel nor
agent-web's Return closes anything of the caller's (cancelverbs.rs close, fleet src/queue/). Any other caller is
refused, writing nothing. On every exit path (an error, Ctrl-C, SIGTERM or SIGHUP) the item is
cancelled if still active and its row, when it has one, dropped.

Either caller's add files its story row on the board at once. A session's row would wait in the
outbox for inbox-triage (ar-7422), where the walk could neither tag it nor take it back, so notes'
intake admits agent-queue's story row of an item whose slug starts `aw-walk-` past the outbox
(admission.json row notes-admit-walk, ask HyR3Vo; notes-cli self_filing.rs inboxes_row). An item with
no row is refused at setup.

Park and unpark exit and resume a live claude (claude-acct park|unpark), so they run only on a claude
the walk starts itself. agent-web plans a session action against the sessions of its own host
(hub-core session_actions gather), so the claude starts there, through fleet-host-run, in tmux server
CLAUDE_SERVER: one haiku turn in a scratch dir, user settings off (no hooks), typed into a shell so a
park keeps its pane. Park waits, bounded, for the session's page to draw Park on an idle claude; a
claude that never shows prints `refused park: <why>` and unpark skips. The claude's tmux session, its
parked ledger and lock, and its scratch dir go on every exit path.

The controls, in the order they run (return with a why closes the item, so it runs last):
  park           Park session on the walk's own claude: ok on the session bar's "done."
  unpark         Unpark session on it once its page offers Unpark: ok on "done."
  return-no-why  arm Return to board with no why: ok when Yes stays disabled and the input reads (required)
  bump           change the item's priority select: ok when the select keeps the new priority
  tag            the row's Tags... dialog on the Board (its `id:=` link, once the row reads the priority
                 bump left), adding WALK_TAG: ok on "Tags saved."
  action-load    /api/action refused in this browser only, then restored: ok when the item's bar
                 says "Actions not read" with a Retry, and the Retry after the restore draws its buttons
  return-why     Return to board with a why: ok on the bar's "done."
Each prints one line, `<word> <control>[: <reason>]`, a tab, and its screenshot path. The word is
`ok`, `refused` (the page refused and said why), `skip` (not driven: the control it needs did not
run, no screenshot) or `fail` (it showed neither, or showed the wrong thing); any fail exits 1. An ok whose
write has no line naming the item or row in actions.jsonl of agent-web's audit store (store_dir audit, read on its host) is a fail too.

/api/action is read once a page, at load, and kept in localStorage (actbar.js abRead, query.js
keptWrite), so a fetch wrapped after the load can never show its not-read line: the walk refuses that
path at the network layer of its own Firefox, from Marionette's chrome context, before the load.
The kept rows are cleared from a page on the walk's base, since localStorage is per host: the
step before may end on another site's host (tag ends on the Board, the work site's), and a clear
there leaves the base's rows to draw the bar's buttons (ar-10021).
"""
import json
import os
import re
import shlex
import signal
import subprocess
import sys
import time

# The hold that keeps the walk's item from ever starting: a moment far past any run of it.
WALK_HOLD = "at:2099-01-01T00:00"
WALK_PROJECT = "agent-runtime"
WALK_TAG = "walked"
WALK_FROM, WALK_TO = "low", "normal"
WALK_WHY = "agent-web-shot --walk: its own test item"
# Each control, in the order it runs, and the audit action its ok write leaves (hub-core audit names,
# prefix-matched: item.returned, item.bumped, board.tagged), or None for a control that writes nothing.
CONTROLS = (("return-no-why", None), ("bump", "item.bump"), ("tag", "board.tag"), ("action-load", None),
            ("return-why", "item.return"))
# The session controls, run before the item's, and the audit action each ok leaves (session.parked,
# session.unparked: hub-core audit past()).
CLAUDE_CONTROLS = (("park", "session.park"), ("unpark", "session.unpark"))
# How long a control waits in the page for its outcome before it reads as shown nothing, under
# agent-web-shot's script timeout.
WAIT_MS = 15000
# How long a session control waits for agent-web's answer: it answers within RUN_MAX (hub-core
# session_actions, 90 s), and a park or unpark waits on a claude exiting or resuming.
RUN_WAIT_MS = 95000
# The script timeout of the walk's browser, one WAIT_MS past its longest script: a session control
# waits on its button, its confirm and agent-web's answer; an item control chains up to four WAIT_MS waits.
SCRIPT_TIMEOUT_MS = max(2 * WAIT_MS + RUN_WAIT_MS, 4 * WAIT_MS) + WAIT_MS
# The item and its row reach agent-web's host by store-sync and the notes sync, which no page event
# names, so the record's page is opened again at this cadence until it shows the record, bounded;
# each look at a drawn page waits SEEN_WAIT_MS for the record to show.
SEEN_EVERY_S, SEEN_TRIES, SEEN_WAIT_MS = 5, 24, 2000
# agent-web reads its host's sessions on a cadence of its own (a probe claude on 2026-12-14 showed
# about two minutes after its start), so the walk's claude gets twice the item's tries.
CLAUDE_TRIES = 2 * SEEN_TRIES
# The walk's claude: its own tmux server on agent-web's host, so nothing of the fleet's shares it; the
# cheapest model an account runs (the Lazer gateway is cheaper, but park refuses a claude on it); a
# one-turn ask whose answer is in neither the ask nor the banner (its cwd holds the slug's digits), so
# the pane showing it means the turn ran.
CLAUDE_SERVER = "aw-walk"
CLAUDE_MODEL = "haiku"
CLAUDE_ASK, CLAUDE_SAID = "Reply with only the text sum= followed by the sum of 20 and 22 in digits.", "sum=42"
# A guard on each queue or notes call, so a hung one cannot hold the cleanup.
CALL_TIMEOUT_S = 60
# The newest audit lines on agent-web's host, the store path resolved there by store_dir, never spelled. Each
# machine's lines are in its own segments and lead with `{"at":<epoch>`, so a plain sort puts the newest last.
AUDIT_TAIL = """bash -c '. "$HOME/.local/lib/agent-store.sh" && "$HOME/.local/bin/agent-core" seglog read "$(store_dir audit)/actions.jsonl" | sort | tail -n 2000'"""


def walk_line(word, control, reason, png):
    """One control's line: `<word> <control>[: <reason>]<TAB><png>`."""
    return f"{word} {control}{': ' + reason if reason else ''}\t{png}"


def run_here(argv):
    """Run argv here: (exit code, stdout, stderr)."""
    try:
        r = subprocess.run(argv, capture_output=True, text=True, timeout=CALL_TIMEOUT_S)
    except (OSError, subprocess.TimeoutExpired) as e:
        return 127, "", str(e)
    return r.returncode, r.stdout, r.stderr


class QueueUnread(Exception):
    """agent-queue list failed or timed out: whether the item is there is not known."""


def item_of(slug, run=run_here):
    """The active item `slug` as list --json gives it, or None when it is not active. Raises
    QueueUnread when the list could not be read, so an unread queue never reads as no item."""
    rc, out, err = run(["agent-queue", "list", "--json", "--state", "active"])
    if rc != 0:
        raise QueueUnread(f"agent-queue list exited {rc}: {(err or out).strip()}")
    for line in out.splitlines():
        try:
            i = json.loads(line)
        except ValueError:
            continue
        if i.get("slug") == slug:
            return i
    return None


def own_session(run=run_here):
    """`<server>:<session>` of the caller's tmux session, as agent-queue's own_session spells it, or None
    outside tmux."""
    sock = os.environ.get("TMUX", "").split(",")[0]
    if not sock:
        return None
    rc, out, _ = run(["tmux", "display-message", "-p", "#{session_name}"])
    name = out.strip() if rc == 0 else ""
    return f"{os.path.basename(sock)}:{name}" if name else None


class Record:
    """The walk's own item and row: made by `make`, undone by `undo`, which every exit path runs."""

    def __init__(self, slug, run=run_here):
        self.slug, self.run, self.row, self.added = slug, run, None, False

    def make(self):
        """Add the item and read its row (`<board>:<id>`). Exits, having written nothing, when the caller
        is neither the human nor a session in tmux; exits after undoing the add when the item has no row. A
        session's running record is moved back to queued, held, as the human's is added."""
        rc, out, _ = self.run(["agent-panel", "caller", "--json"])
        try:
            kind = json.loads(out).get("kind") if rc == 0 else None
        except ValueError:
            kind = None
        if kind == "human":
            how = ["--tags", WALK_HOLD]
        elif kind == "session":
            sess = own_session(self.run)
            if not sess:
                sys.exit("agent-web-shot: --walk: refused setup: this session is not in tmux, and a session's walk item"
                         " is recorded on its own tmux session (agent-queue add --running --session)")
            how = ["--running", "--session", sess, "--tags", WALK_HOLD]
        else:
            sys.exit(f"agent-web-shot: --walk: refused setup: the caller is {kind or 'unknown'}, and only the human's"
                     " or a session's add goes into the queue (agent-queue pull_ok), so the walk would file a board row")
        title = f"agent-web walk {self.slug}: an item agent-web-shot --walk drives and removes"
        # Set before the add, so a signal during it still runs undo, which looks for the item.
        self.added = True
        # With no Claude session id the item records no `sessions:`, so session outcomes never join the caller's
        # session (its cost, its items) to this throwaway, as settle.sh and plan.sh add for another's work.
        rc, out, err = self.run(["env", "-u", "CLAUDE_CODE_SESSION_ID", "agent-queue", "add", "--project", WALK_PROJECT,
                                 "--priority", WALK_FROM, *how,
                                 "--slug", self.slug, "--title", title,
                                 "Never run: agent-web-shot --walk made this item to drive agent-web's controls on, and removes it."])
        if rc != 0:
            sys.exit(f"agent-web-shot: --walk: refused setup: agent-queue add exited {rc}: {(err or out).strip()}")
        if kind == "session":
            rc, out, err = self.run(["agent-queue", "move", self.slug, "queued", "--if", "running"])
            if rc != 0:
                sys.exit(f"agent-web-shot: --walk: refused setup: agent-queue move {self.slug} queued exited {rc}:"
                         f" {(err or out).strip()}")
        try:
            i = item_of(self.slug, self.run)
        except QueueUnread as e:
            sys.exit(f"agent-web-shot: --walk: refused setup: {e}")
        if not i:
            sys.exit(f"agent-web-shot: --walk: refused setup: agent-queue add wrote no active item {self.slug}")
        if not i.get("row"):
            sys.exit(f"agent-web-shot: --walk: refused setup: item {self.slug} has no story row (it went to the outbox:"
                     " is admission row notes-admit-walk on?)")
        self.row = i["row"]

    def undo(self):
        """Cancel the item if still active and drop its row; each step that fails is said on stderr
        with the command to finish it by hand. Returns True when nothing was left."""
        if not self.added:
            return True
        clean, row = True, self.row
        cancel = ["agent-queue", "drop", self.slug, "--as", "moot", "--why", WALK_WHY]
        try:
            i = item_of(self.slug, self.run)
        except QueueUnread as e:
            # Not known whether it is there: try the cancel anyway, and say so.
            clean, i = False, {}
            print(f"agent-web-shot: --walk: could not read the queue ({e}): cancelling {self.slug} anyway", file=sys.stderr)
        steps = []
        if i is not None:
            steps.append((f"cancel {self.slug}", cancel))
            # A signal between the add and make's row read leaves self.row unset: the item names it.
            row = row or i.get("row")
        if row:
            board, _, rid = row.partition(":")
            steps.append((f"drop row {row}", ["notes", "ptask", board, "--owner", "agent", "drop", rid, "--why", WALK_WHY]))
        for what, argv in steps:
            rc, out, err = self.run(argv)
            if rc != 0:
                clean = False
                print(f"agent-web-shot: --walk: could not {what} ({(err or out).strip()}): run {' '.join(argv)}", file=sys.stderr)
        return clean


def claude_start_script(name):
    """sh, on agent-web's host: start the walk's claude in tmux session `name` of CLAUDE_SERVER, typed into
    the pane's shell (a park exits claude and keeps the pane, an unpark types its resume there), step the
    folder trust prompt and wait for its answer (claude-acct trust, bounded by CLAUDE_ACCT_MOVE_TIMEOUT),
    and print `<pane> <window index> <session id>`, the id from the running sessions `agent-core live files` lists
    (a failed list exits 1 naming it, never "no registry entry"). Under bash, for its herestring, whatever sh the host has."""
    q, srv = shlex.quote(name), shlex.quote(CLAUDE_SERVER)
    launch = shlex.quote(f"claude-acct run --model {CLAUDE_MODEL} --setting-sources project {shlex.quote(CLAUDE_ASK)}")
    return "exec bash -c " + shlex.quote(f"""set -eu
n={q}; d="$HOME/.cache/aw-walk/$n"
mkdir -p "$d"
pw=$(tmux -L {srv} new-session -d -s "$n" -c "$d" -x 200 -y 50 -P -F '#{{pane_id}} #{{window_index}}')
set -- $pw
tmux -L {srv} send-keys -t "$1" -l {launch}
tmux -L {srv} send-keys -t "$1" Enter
claude-acct trust {srv} "$1" {shlex.quote(CLAUDE_SAID)} >&2 || {{ echo "its pane never showed the answer {CLAUDE_SAID}" >&2; exit 1; }}
fs=$("$HOME/.local/bin/agent-core" live files) || {{ echo "agent-core live files failed, so its session id is unknown" >&2; exit 1; }}
s=$(while IFS= read -r f; do
  jq -r --arg n "$n" --arg p "$1" 'select((.tmux // "") | startswith($n + ":") and endswith("." + $p)) | .sessionId' "$f" 2>/dev/null || true
done <<<"$fs" | head -n 1)
[ -n "$s" ] || {{ echo "its claude in $1 has no live session registry entry (agent-core live files)" >&2; exit 1; }}
printf '%s %s %s\\n' "$1" "$2" "$s"
""")


def claude_undo_script(name):
    """sh, on agent-web's host: kill the walk's tmux session (and its claude), remove a parked ledger and
    lock claude-acct left for it and its scratch dir; exit 1 naming what is still there. Under bash, as
    agent-store.sh is, whatever sh the host has."""
    q, srv = shlex.quote(name), shlex.quote(CLAUDE_SERVER)
    return "exec bash -c " + shlex.quote(f"""n={q}
tmux -L {srv} kill-session -t "=$n" 2>/dev/null
. "$HOME/.local/lib/agent-store.sh"
p="${{CLAUDE_ACCT_PARKED_DIR:-$(store_dir parked)}}"
rm -f "$p/$n" "$p/.lock.$n"
rm -rf "$HOME/.cache/aw-walk/$n"
left=""
tmux -L {srv} has-session -t "=$n" 2>/dev/null && left="tmux session {CLAUDE_SERVER}/$n"
[ -e "$p/$n" ] && left="$left ledger $p/$n"
[ -z "$left" ] || {{ echo "left:$left" >&2; exit 1; }}
""")


class Claude:
    """The walk's own claude on agent-web's host, for park and unpark: started by `start`, removed by
    `undo`, which every exit path runs. `host_run(script)` runs sh there and exits on a failure."""

    def __init__(self, name, host_run):
        self.name, self.host_run, self.started = name, host_run, False
        self.sid = self.target = None

    def start(self):
        """Start it and read its session id and agent-web target; None, else why it could not."""
        # Set before the start, so a signal during it still runs undo.
        self.started = True
        try:
            out = self.host_run(claude_start_script(self.name)).split()
        except SystemExit as e:
            if isinstance(e.code, int):  # a signal (_exit_on_signal), not host_run's refusal
                raise
            return f"the walk could not start its claude on agent-web's host: {e}"
        if len(out) != 3:
            return f"the walk's claude start printed {' '.join(out)!r}, not a pane, window and session id"
        _, win, self.sid = out
        self.target = f"{CLAUDE_SERVER}/{self.name}:{win}"
        return None

    def undo(self):
        """Remove the claude and what a park of it left, once: a failure is said with what to run by hand,
        never tried again. True when nothing was left."""
        if not self.started:
            return True
        self.started = False
        try:
            self.host_run(claude_undo_script(self.name))
        except SystemExit as e:
            if isinstance(e.code, int):
                raise
            print(f"agent-web-shot: --walk: could not remove its claude {CLAUDE_SERVER}/{self.name} ({e}): on agent-web's"
                  f" host run tmux -L {CLAUDE_SERVER} kill-session -t {self.name}, then bash -c '. ~/.local/lib/agent-store.sh;"
                  f" p=$(store_dir parked); rm -f \"$p/{self.name}\" \"$p/.lock.{self.name}\"'",
                  file=sys.stderr)
            return False
        return True


def _exit_on_signal(sig, _frame):
    raise SystemExit(128 + sig)


def item_target(slug, rid):
    """Whether an audit target is the item `slug` or a row line carrying `id:<rid>` (board writes
    target the raw line), never a longer id that starts with it."""
    row = re.compile(rf"\bid:{re.escape(rid)}(?![\w-])") if rid else None
    return lambda t: t == slug or bool(row and row.search(t))


def session_target(name):
    """Whether an audit target is the walk's tmux session `name`: agent-web's `CLAUDE_SERVER/<name>:<window>`,
    or claude-acct's `<name>` and `<name>:%<pane>` (it names no server)."""
    one = re.compile(rf"^(?:{re.escape(CLAUDE_SERVER)}/)?{re.escape(name)}(?::|$)")
    return lambda t: bool(one.search(t))


def audited(lines, since, prefix, hit):
    """True when an ok audit line at or after `since` has an action starting with `prefix` and a
    target `hit` takes (item_target, session_target)."""
    for line in lines:
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if not isinstance(e, dict) or e.get("at", 0) < since or e.get("outcome", "ok") != "ok":
            continue
        if str(e.get("action", "")).startswith(prefix) and hit(str(e.get("target", ""))):
            return True
    return False


# Each control's page script starts with these: `until(test)` resolves with test()'s first truthy
# answer as the page changes, or null after WAIT_MS (a timeout guard: the page names no end), and
# `bar()` is the item's action bar (actbar.js data-abar="item:<slug>").
PRELUDE = r"""
const done = arguments[arguments.length - 1], [slug, waitMs] = arguments;
const until = (test, ms = waitMs) => new Promise((res) => {
  const now = test(); if (now) return res(now);
  const mo = new MutationObserver(() => { const v = test(); if (v) { mo.disconnect(); clearTimeout(t); res(v); } });
  const t = setTimeout(() => { mo.disconnect(); res(null); }, ms);
  mo.observe(document.documentElement, { subtree: true, childList: true, attributes: true, characterData: true });
});
const bar = () => document.querySelector(`[data-abar="item:${CSS.escape(slug)}"]`);
// The open session's bar (app.js renderActs draws it in #acts).
const sbar = () => document.querySelector('#acts [data-abar^="session:"]');
const words = (el) => (el ? el.textContent.replace(/\s+/g, " ").trim() : "");
// What a run on bar element b said (actbar.js abRun): {ok} on "done.", {refused: why} on "failed.", else null.
const outcome = (b) => {
  if (/: done\./.test(words(b))) return { ok: "" };
  const e = b?.querySelector(".err");
  return e && / failed\. /.test(words(e)) ? { refused: words(e).replace(/^.* failed\. /, "") } : null;
};
const type = (el, v) => { el.value = v; el.dispatchEvent(new Event("input", { bubbles: true })); };
// Return to board armed on the item's bar: {yes, why} (its confirm and why input), or {fail}.
const armReturn = async () => {
  const go = await until(() => bar()?.querySelector('[data-abn="item-return"]'));
  if (!go) return { fail: `no Return to board on the item's bar (it reads "${words(bar())}")` };
  go.click();
  const yes = await until(() => bar()?.querySelector("[data-abgo]"));
  const why = bar()?.querySelector('[data-abin="why"]');
  if (!yes || !why) return { fail: `Return to board armed with no ${yes ? "why input" : "confirm"}` };
  return { yes, why };
};
"""

# The item's bar once agent-web shows the item queued, holding that state's own Return to board
# (the pipeline gives item-return to queued alone), or the failed read's line (not read): true once there.
# A session's item is added running and moved queued, and agent-web may still draw the running bar
# (Comment, Stop and cancel) after the move (measured: over a minute in 2 of 3 live walks, 2026-12-16,
# ar-10021), so any button is not enough (ar-10029).
SEEN_ITEM = PRELUDE + r"""
until(() => bar() && (bar().querySelector('[data-abn="item-return"]') || /Actions not read/.test(words(bar())))).then((b) => done(!!b));
"""

# The row's line on the Board (its id in a <code> cell), and with a priority given, its priority cell
# (board.js bLine, .qprio) reading it: true once there. agent-web answers the first read after a write
# from its kept copy and redraws on `ready` (cache.rs ReadCache::clear), so a row the bump retagged
# (agent-queue contract.md, bump) first draws with its old line, which Save tags' --exact write refuses.
SEEN_ROW = PRELUDE + r"""
const [, , rid, prio] = arguments;
const line = () => [...document.querySelectorAll("tr.jr code")].find((c) => c.textContent.trim() === rid)?.closest("tr");
until(() => line() && (!prio || line().querySelector(".qprio")?.textContent.trim() === prio)).then((b) => done(!!b));
"""

RETURN_NO_WHY = PRELUDE + r"""
(async () => {
  const { yes, why, fail } = await armReturn();
  if (fail) return { fail };
  const label = why.getAttribute("aria-label") || why.placeholder || "";
  if (!yes.disabled) return { fail: `Yes is enabled with no why typed (the input reads "${label}")` };
  if (!/\(required\)/.test(label)) return { fail: `Yes is disabled but the input reads "${label}", not (required)` };
  return { ok: "" };
})().then(done);
"""

CANCEL_ARMED = PRELUDE + r"""
const no = bar()?.querySelector("[data-abno]"); if (no) no.click(); done(!!no);
"""

# The priority select on the opened item (queue.js qBump): mutate marks it aria-busy in the change
# itself, and the row is drawn again from the server's answer, or put back with the refusal said.
BUMP = PRELUDE + r"""
const to = arguments[2];
(async () => {
  const sel = () => document.querySelector(`select[data-bump="${CSS.escape(slug)}"]`);
  const s = await until(sel);
  if (!s) return { fail: "no priority select on the item" };
  if (s.value === to) return { fail: `the item is at ${to} already` };
  s.value = to;
  s.dispatchEvent(new Event("change", { bubbles: true }));
  const pend = `[data-pending="bump:${CSS.escape(slug)}"]`;
  const settled = await until(() => !document.querySelector(`${pend}[aria-busy]`) && sel());
  if (!settled) return { fail: `the bump to ${to} never settled` };
  if (settled.value === to) return { ok: "" };
  const err = [...document.querySelectorAll("#flow .err")].map(words).find(Boolean);
  return err ? { refused: err } : { fail: `the priority went back to ${settled.value} with no reason shown` };
})().then(done);
"""

# The row on the Board (board.js): its line opened, Tags..., the tag typed, Save tags; the dialog
# says a refusal (#b-tag-msg), the page head says "Tags saved." (#b-msg).
TAG = PRELUDE + r"""
const [, , rid, tag] = arguments;
(async () => {
  const line = await until(() => [...document.querySelectorAll("tr.jr code")].find((c) => c.textContent.trim() === rid)?.closest("tr"));
  if (!line) return { fail: `row ${rid} is not on the Board` };
  line.click();
  const btn = await until(() => document.querySelector(".bopen [data-tag]"));
  if (!btn) return { fail: `row ${rid} opened with no Tags... button` };
  btn.click();
  const box = await until(() => document.getElementById("b-tag-in"));
  if (!box) return { fail: "Tags... opened no dialog" };
  type(box, tag);
  document.getElementById("b-tag-go").click();
  const out = await until(() => {
    const said = words(document.getElementById("b-tag-msg")), head = document.getElementById("b-msg");
    if (said) return { refused: said };
    if (head && words(head)) return head.classList.contains("err") ? { refused: words(head) } : { said: words(head) };
    return null;
  });
  if (!out) return { fail: "Save tags said nothing" };
  if (!out.said) return out;
  return /Tags saved/.test(out.said) ? { ok: "" } : { fail: `Save tags said "${out.said}"` };
})().then(done);
"""

# The kept reads go (query.js keeps /api/action's rows in localStorage), so the next load reads
# /api/action, and that read is the one refused. It runs on a page of the walk's base, whose
# origin holds the rows. The profile is a scratch one: nothing else is lost.
DROP_KEPT = "localStorage.clear();"

# Chrome context: every request this browser makes for /api/action is refused, until UNBREAK.
BREAK = r"""
const o = { observe(ch) { ch.QueryInterface(Ci.nsIHttpChannel); if (ch.URI.filePath === "/api/action") ch.cancel(Cr.NS_ERROR_CONNECTION_REFUSED); } };
Services.obs.addObserver(o, "http-on-modify-request");
window.__awWalkBreak = o;
"""
UNBREAK = r"""
if (window.__awWalkBreak) Services.obs.removeObserver(window.__awWalkBreak, "http-on-modify-request");
delete window.__awWalkBreak;
"""

NOT_READ = PRELUDE + r"""
until(() => { const b = bar(); return b && /Actions not read/.test(words(b)) && b.querySelector("[data-abretry]:not([disabled])") && words(b); })
  .then((w) => done(w ? { seen: w } : { fail: `with /api/action refused the item's bar reads "${words(bar())}", no not-read line with a Retry` }));
"""

RETRY = PRELUDE + r"""
(async () => {
  const r = bar()?.querySelector("[data-abretry]");
  if (!r) return { fail: "the Retry went away before the restore" };
  r.click();
  const b = await until(() => bar()?.querySelector("[data-abn]"));
  return b ? { ok: "" } : { fail: `Retry after the restore drew no buttons (the bar reads "${words(bar())}")` };
})().then(done);
"""

RETURN_WHY = PRELUDE + r"""
const why = arguments[2];
(async () => {
  const armed = await armReturn();
  if (armed.fail) return armed;
  type(armed.why, why);
  const yes = await until(() => { const y = bar()?.querySelector("[data-abgo]"); return y && !y.disabled && y; });
  if (!yes) return { fail: "Yes stayed disabled with a why typed" };
  yes.click();
  const out = await until(() => outcome(bar()));
  return out || { fail: `Yes said nothing (the bar reads "${words(bar())}")` };
})().then(done);
"""


# The walk's claude on its session page, ready for `verb`: its bar offers the verb, and for a park the
# header reads idle (claude-acct parks only an idle claude). True once there.
SEEN_CLAUDE = PRELUDE + r"""
const verb = arguments[2];
until(() => sbar()?.querySelector(`[data-abn="${verb}"]`)
  && (verb !== "park" || document.querySelector("#d-dot")?.classList.contains("idle"))).then((b) => done(!!b));
"""

# Press `verb` on the session's bar, then its Yes, and wait runMs for agent-web's answer.
SESSION_RUN = PRELUDE + r"""
const [, , verb, runMs] = arguments;
(async () => {
  const go = await until(() => sbar()?.querySelector(`[data-abn="${verb}"]`));
  if (!go) return { fail: `no ${verb} on the session's bar (it reads "${words(sbar())}")` };
  go.click();
  const yes = await until(() => { const y = sbar()?.querySelector("[data-abgo]"); return y && !y.disabled && y; });
  if (!yes) return { fail: `${verb} armed with no enabled Yes` };
  yes.click();
  const out = await until(() => outcome(sbar()), runMs);
  return out || { fail: `Yes said nothing in ${runMs / 1000} s (the bar reads "${words(sbar())}")` };
})().then(done);
"""

# What agent-web's sessions table holds for the walk's claude, to say why it never showed: its rows'
# target, bucket and session id, or the status the read failed with.
LISTED = PRELUDE + r"""
fetch(`/api/sessions/table?q=${encodeURIComponent(arguments[2])}`, { credentials: "same-origin" })
  .then(async (r) => done(r.ok ? JSON.stringify(await r.json()).slice(0, 400) : `HTTP ${r.status}`))
  .catch((e) => done(`the read failed: ${e}`));
"""


class Walk:
    """The controls, driven in the scratch browser `m`; `ready(hash)` loads the site's #hash fresh,
    waits for its drawn mark and says whether it drew; `shoot(name)` saves the page and gives its
    path. A browser error, or a page that never draws, raises: run_walk says it as that control's fail."""

    def __init__(self, m, rec, ready, shoot):
        self.m, self.rec, self.ready, self.shoot = m, rec, ready, shoot
        # The priority the item's row carries now, as bump left it; None once a bump's outcome is unknown.
        self.prio = WALK_FROM

    def js(self, script, *args, wait_ms=WAIT_MS):
        try:
            return self.m.cmd("WebDriver:ExecuteAsyncScript", script=script, args=[self.rec.slug, wait_ms, *args])["value"]
        except RuntimeError as e:
            return {"fail": f"the page script failed: {e}"}

    def seen(self, h, probe, *args, tries=SEEN_TRIES):
        """Load #h again until `probe` finds the record on it: the item and its row reach agent-web's
        host by store-sync and the notes sync, and a session by agent-web's own read of its host, which
        no page event names. False when it never did."""
        for n in range(tries):
            self.load(h)
            if self.js(probe, *args, wait_ms=SEEN_WAIT_MS) is True:
                return True
            if n + 1 < tries:
                time.sleep(SEEN_EVERY_S)
        return False

    def load(self, h):
        if not self.ready(h):
            raise RuntimeError(f"#{h} did not draw (stderr says how)")

    def open_item(self):
        return self.seen(f"flow/{self.rec.slug}", SEEN_ITEM)

    def chrome(self, script):
        self.m.cmd("Marionette:SetContext", value="chrome")
        try:
            self.m.cmd("WebDriver:ExecuteScript", script=script, args=[])
        finally:
            self.m.cmd("Marionette:SetContext", value="content")

    def session(self, claude, verb):
        """Park or unpark the walk's claude from its session page, once the page offers the verb."""
        if not self.seen(f"sessions/sessions/{claude.sid}", SEEN_CLAUDE, verb, tries=CLAUDE_TRIES):
            listed = self.js(LISTED, claude.name)
            why = (f"its session page never offered {verb.capitalize()} on an idle claude in"
                   f" {CLAUDE_TRIES * SEEN_EVERY_S} s (/api/sessions/table?q={claude.name}: {listed})")
            return {"refused" if verb == "park" else "fail": why}, self.shoot(verb)
        r = self.js(SESSION_RUN, verb, RUN_WAIT_MS, wait_ms=WAIT_MS)
        return r, self.shoot(verb)

    def return_no_why(self):
        r = self.js(RETURN_NO_WHY)
        png = self.shoot("return-no-why")
        self.js(CANCEL_ARMED)
        return r, png

    def bump(self):
        r = self.js(BUMP, WALK_TO)
        got = r if isinstance(r, dict) else {}
        self.prio = WALK_TO if "ok" in got else WALK_FROM if "refused" in got else None
        return r, self.shoot("bump")

    def tag(self):
        board, _, rid = self.rec.row.partition(":")
        # The row on its project's Rows, where Board's verbs are: they open on `mine`, the human's
        # rows, and list an agent's row there only when an exact `id:=` names it (table.rs on_chip).
        if not self.seen(f"projects/{board}/rows?q=id:={rid}", SEEN_ROW, rid, self.prio):
            at = f" at priority {self.prio}" if self.prio else ""
            return {"fail": f"row {rid} never showed on the Board{at}"}, self.shoot("tag")
        r = self.js(TAG, rid, WALK_TAG)
        return r, self.shoot("tag")

    def action_load(self):
        # Refused first, so no read of /api/action can keep its rows again after the clear; the
        # item loads on the base before the clear, so the clear empties the base's own storage.
        self.chrome(BREAK)
        try:
            self.load(f"flow/{self.rec.slug}")
            self.m.cmd("WebDriver:ExecuteScript", script=DROP_KEPT, args=[])
            self.load(f"flow/{self.rec.slug}")
            seen = self.js(NOT_READ)
            png = self.shoot("action-load")
        finally:
            self.chrome(UNBREAK)
        if not isinstance(seen, dict) or "seen" not in seen:
            return seen, png
        return self.js(RETRY), png

    def return_why(self):
        self.load(f"flow/{self.rec.slug}")
        r = self.js(RETURN_WHY, WALK_WHY)
        return r, self.shoot("return-why")


def judge(r, audit, hit, what, host_run, since):
    """A control's (word, reason) from its page result `r`; an ok write is an ok only once agent-web's
    audit has an `audit`* line whose target `hit` takes (`what` names it in the fail)."""
    r = r if isinstance(r, dict) else {"fail": f"the page answered {r!r}"}
    word = next((w for w in ("ok", "refused", "skip") if w in r), "fail")
    reason = r.get(word) or ""
    if word == "ok" and audit:
        try:
            if not audited(host_run(AUDIT_TAIL).splitlines(), since, audit, hit):
                word, reason = "fail", f"the page said done, but actions.jsonl has no {audit}* line for {what}"
        except SystemExit as e:
            word, reason = "fail", f"the page said done, but agent-web's audit could not be read ({e})"
    return word, reason


def drive(walk, method, *args):
    """Run a Walk control: (result, png), the browser's own failure said as a fail."""
    try:
        return getattr(walk, method)(*args)
    except (RuntimeError, OSError) as e:  # Marionette's refusal, or the browser gone
        return {"fail": f"the browser failed it: {e}"}, ""


def walk_claude(walk, claude, host_run, since):
    """Park then unpark the walk's own claude, print both lines, and remove it. The fail count."""
    fails, parked = 0, False
    why = claude.start()
    for control, audit in CLAUDE_CONTROLS:
        if why:
            r, png = ({"refused": why} if control == "park" else {"skip": "park did not run"}), ""
        elif control == "unpark" and not parked:
            r, png = {"skip": "park was not ok, so there is nothing of the walk's to unpark"}, ""
        else:
            r, png = drive(walk, "session", claude, control)
        word, reason = judge(r, audit, session_target(claude.name), claude.target, host_run, since)
        parked = parked or (control == "park" and word == "ok")
        fails += word == "fail"
        print(walk_line(word, control, reason, png), flush=True)
    if not claude.undo():
        fails += 1
    return fails


def run_walk(m, base, ready, shoot, host_run, slug=None, run=run_here):
    """Make the record, park and unpark the walk's own claude, drive each item control, print each
    line, check the audit, undo the claude and the record. Returns the exit code: 1 when any
    control failed or the claude could not be removed."""
    # notes' intake files the story row of an `aw-walk-` item at once (notes-cli self_filing.rs WALK_ITEM,
    # whose test pins this line)
    slug = slug or "aw-walk-" + time.strftime("%y%m%d-%H%M%S")
    rec, claude = Record(slug, run), Claude(slug, host_run)
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, _exit_on_signal)
    since = int(time.time()) - 60  # the audit host's clock may run behind this one
    fails = 0
    try:
        rec.make()  # first: a caller it refuses gets no claude started
        walk = Walk(m, rec, ready, shoot)
        fails += walk_claude(walk, claude, host_run, since)
        try:
            shown = walk.open_item()
        except (RuntimeError, OSError) as e:
            shown = False
            print(f"agent-web-shot: --walk: {e}", file=sys.stderr)
        if not shown:
            print(walk_line("fail", "open", f"agent-web never showed item {slug} queued (its Return to board) at {base}/#flow/{slug}", shoot("open")), flush=True)
            return 1
        rid = rec.row.partition(":")[2]
        for control, audit in CONTROLS:
            r, png = drive(walk, control.replace("-", "_"))
            word, reason = judge(r, audit, item_target(slug, rid), f"{slug} or {rid}", host_run, since)
            fails += word == "fail"
            print(walk_line(word, control, reason, png), flush=True)
        return 1 if fails else 0
    finally:
        claude.undo()  # a signal before walk_claude's own undo; a failure says what is left
        if not rec.undo():
            print(f"agent-web-shot: --walk: {slug} or its row is left: see above", file=sys.stderr)
