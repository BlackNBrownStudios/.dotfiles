"""agent_web_walk: agent-web-shot --walk, a signed-in walk that drives agent-web's write controls on a
record it makes itself and says, per control, whether it ran or why not.

The record: one queue item and the story row agent-queue files for it. Only an add the queue pulls goes
in (agent-queue pull_ok, lib/caller.sh); any other is filed on the board, leaving no item to drive. So
the walk adds by who calls it (`agent-panel caller`): the human's add is held behind a far `at:`
(WALK_HOLD), so dispatch never starts it; a session's is `--running --session <its own tmux session>`
with the same hold, pulled as a session's own record, then moved back to queued, where agent-web
draws Return to board (flow.json's actions) and the hold keeps it. With the session named, agent-queue
records no window (add.sh add_resolve), and the move to queued drops the session, so neither the walk's cancel nor
agent-web's Return closes anything of the caller's (settle.sh cancel_close). Any other caller is
refused, writing nothing. On every exit path (an error, Ctrl-C, SIGTERM or SIGHUP) the item is
cancelled if still active and its row, when it has one, dropped.

A session's add files its story row through notes' one intake path (ar-7422, notes-cli intake.rs):
the line waits in the outbox for inbox-triage, so the item has no row while the walk runs. The tag
control then prints `skip`, and the other four run on the item alone. The walk cannot take that line
back: inbox-triage reads it after the item closed and drops it (ask EGQ53u: file it at once instead).

The controls, in the order they run (return with a why closes the item, so it runs last):
  return-no-why  arm Return to board with no why: ok when Yes stays disabled and the input reads (required)
  bump           change the item's priority select: ok when the select keeps the new priority
  tag            the row's Tags... dialog on the Board, adding WALK_TAG: ok on "Tags saved."
  action-load    /api/action refused in this browser only, then restored: ok when the item's bar
                 says "Actions not read" with a Retry, and the Retry after the restore draws its buttons
  return-why     Return to board with a why: ok on the bar's "done."
Each prints one line, `<word> <control>[: <reason>]`, a tab, and its screenshot path. The word is
`ok`, `refused` (the page refused and said why), `skip` (not driven: no row to drive it on, no
screenshot) or `fail` (it showed neither, or showed the wrong thing); any fail exits 1. An ok whose
write has no line naming the item or row in actions.jsonl of agent-web's audit store (store_dir audit, read on its host) is a fail too.

/api/action is read once a page, at load, and kept in localStorage (actbar.js abRead, query.js
keptWrite), so a fetch wrapped after the load can never show its not-read line: the walk refuses that
path at the network layer of its own Firefox, from Marionette's chrome context, before the load.
"""
import json
import os
import re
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
# prefix-matched: item.returned, queue.bumped, board.tagged), or None for a control that writes nothing.
CONTROLS = (("return-no-why", None), ("bump", "queue.bump"), ("tag", "board.tag"), ("action-load", None),
            ("return-why", "item.return"))
# How long a control waits in the page for its outcome before it reads as shown nothing, under
# agent-web-shot's script timeout.
WAIT_MS = 15000
# The script timeout of the walk's browser: a control's script chains up to four such waits.
SCRIPT_TIMEOUT_MS = 4 * WAIT_MS
# The item and its row reach agent-web's host by store-sync and the notes sync, which no page event
# names, so the record's page is opened again at this cadence until it shows the record, bounded;
# each look at a drawn page waits SEEN_WAIT_MS for the record to show.
SEEN_EVERY_S, SEEN_TRIES, SEEN_WAIT_MS = 5, 24, 2000
# A guard on each queue or notes call, so a hung one cannot hold the cleanup.
CALL_TIMEOUT_S = 60
# The newest audit lines on agent-web's host, the store path resolved there by store_dir, never spelled.
AUDIT_TAIL = """bash -c '. "$HOME/.local/lib/agent-store.sh" && tail -n 2000 "$(store_dir audit)/actions.jsonl"'"""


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
        is neither the human nor a session in tmux; exits after undoing the add when the human's item has no
        row (a session's has none yet: its row goes through intake, and the tag control skips). A session's
        running record is moved back to queued, held, as the human's is added."""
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
        if not i.get("row") and kind == "human":
            sys.exit(f"agent-web-shot: --walk: refused setup: item {self.slug} has no story row (it went to the outbox)")
        self.row = i.get("row") or None

    def undo(self):
        """Cancel the item if still active and drop its row; each step that fails is said on stderr
        with the command to finish it by hand. Returns True when nothing was left."""
        if not self.added:
            return True
        clean, row = True, self.row
        cancel = ["agent-queue", "cancel", self.slug, "--as", "moot", "--why", WALK_WHY]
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
            steps.append((f"drop row {row}", ["notes", "ptask", board, "--agent", "drop", rid, "--why", WALK_WHY]))
        for what, argv in steps:
            rc, out, err = self.run(argv)
            if rc != 0:
                clean = False
                print(f"agent-web-shot: --walk: could not {what} ({(err or out).strip()}): run {' '.join(argv)}", file=sys.stderr)
        return clean


def _exit_on_signal(sig, _frame):
    raise SystemExit(128 + sig)


def audited(lines, since, prefix, slug, rid):
    """True when an ok audit line at or after `since` has an action starting with `prefix` and a
    target that is the item `slug` or a row line carrying `id:<rid>` (board writes target the raw
    line), never a longer id that starts with it."""
    row = re.compile(rf"\bid:{re.escape(rid)}(?![\w-])") if rid else None
    for line in lines:
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if not isinstance(e, dict) or e.get("at", 0) < since or e.get("outcome", "ok") != "ok":
            continue
        target = str(e.get("target", ""))
        if str(e.get("action", "")).startswith(prefix) and (target == slug or (row and row.search(target))):
            return True
    return False


# Each control's page script starts with these: `until(test)` resolves with test()'s first truthy
# answer as the page changes, or null after WAIT_MS (a timeout guard: the page names no end), and
# `bar()` is the item's action bar (actbar.js data-abar="item:<slug>").
PRELUDE = r"""
const done = arguments[arguments.length - 1], [slug, waitMs] = arguments;
const until = (test) => new Promise((res) => {
  const now = test(); if (now) return res(now);
  const mo = new MutationObserver(() => { const v = test(); if (v) { mo.disconnect(); clearTimeout(t); res(v); } });
  const t = setTimeout(() => { mo.disconnect(); res(null); }, waitMs);
  mo.observe(document.documentElement, { subtree: true, childList: true, attributes: true, characterData: true });
});
const bar = () => document.querySelector(`[data-abar="item:${CSS.escape(slug)}"]`);
const words = (el) => (el ? el.textContent.replace(/\s+/g, " ").trim() : "");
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

# The item's bar holding its rows' buttons (read) or the failed read's line (not read): true once there.
SEEN_ITEM = PRELUDE + r"""
until(() => bar() && (bar().querySelector("[data-abn]") || /Actions not read/.test(words(bar())))).then((b) => done(!!b));
"""

# The row's line on the Board (its id in a <code> cell): true once there.
SEEN_ROW = PRELUDE + r"""
const rid = arguments[2];
until(() => [...document.querySelectorAll("tr.jr code")].some((c) => c.textContent.trim() === rid)).then((b) => done(!!b));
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
# /api/action, and that read is the one refused. The profile is a scratch one: nothing else is lost.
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
  const out = await until(() => {
    const t = words(bar());
    if (/: done\./.test(t)) return { ok: "" };
    const e = bar()?.querySelector(".err");
    return e && / failed\. /.test(words(e)) ? { refused: words(e).replace(/^.* failed\. /, "") } : null;
  });
  return out || { fail: `Yes said nothing (the bar reads "${words(bar())}")` };
})().then(done);
"""


class Walk:
    """The controls, driven in the scratch browser `m`; `ready(hash)` loads the site's #hash fresh,
    waits for its drawn mark and says whether it drew; `shoot(name)` saves the page and gives its
    path. A browser error, or a page that never draws, raises: run_walk says it as that control's fail."""

    def __init__(self, m, rec, ready, shoot):
        self.m, self.rec, self.ready, self.shoot = m, rec, ready, shoot

    def js(self, script, *args, wait_ms=WAIT_MS):
        try:
            return self.m.cmd("WebDriver:ExecuteAsyncScript", script=script, args=[self.rec.slug, wait_ms, *args])["value"]
        except RuntimeError as e:
            return {"fail": f"the page script failed: {e}"}

    def seen(self, h, probe, *args):
        """Load #h again until `probe` finds the record on it: the item and its row reach agent-web's
        host by store-sync and the notes sync, which no page event names. False when it never did."""
        for n in range(SEEN_TRIES):
            self.load(h)
            if self.js(probe, *args, wait_ms=SEEN_WAIT_MS) is True:
                return True
            if n + 1 < SEEN_TRIES:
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

    def return_no_why(self):
        r = self.js(RETURN_NO_WHY)
        png = self.shoot("return-no-why")
        self.js(CANCEL_ARMED)
        return r, png

    def bump(self):
        r = self.js(BUMP, WALK_TO)
        return r, self.shoot("bump")

    def tag(self):
        rid = self.rec.row.partition(":")[2]
        if not self.seen(f"projects/all?q={rid}", SEEN_ROW, rid):
            return {"fail": f"row {rid} never showed on the Board"}, self.shoot("tag")
        r = self.js(TAG, rid, WALK_TAG)
        return r, self.shoot("tag")

    def action_load(self):
        self.m.cmd("WebDriver:ExecuteScript", script=DROP_KEPT, args=[])
        self.chrome(BREAK)
        try:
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


def run_walk(m, base, ready, shoot, host_run, slug=None, run=run_here):
    """Make the record, drive each control, print its line, check the audit, undo the record.
    Returns the exit code: 1 when any control failed."""
    slug = slug or "aw-walk-" + time.strftime("%y%m%d-%H%M%S")
    rec = Record(slug, run)
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, _exit_on_signal)
    since = int(time.time()) - 60  # the audit host's clock may run behind this one
    fails = 0
    try:
        rec.make()
        walk = Walk(m, rec, ready, shoot)
        try:
            shown = walk.open_item()
        except (RuntimeError, OSError) as e:
            shown = False
            print(f"agent-web-shot: --walk: {e}", file=sys.stderr)
        if not shown:
            print(walk_line("fail", "open", f"agent-web never showed item {slug} at {base}/#flow/{slug}", shoot("open")), flush=True)
            return 1
        rid = (rec.row or "").partition(":")[2]
        for control, audit in CONTROLS:
            png = ""
            try:
                if control == "tag" and not rec.row:
                    r = {"skip": "the item has no story row: a session's add files it through intake (ar-7422)"}
                else:
                    r, png = getattr(walk, control.replace("-", "_"))()
            except (RuntimeError, OSError) as e:  # Marionette's refusal, or the browser gone
                r = {"fail": f"the browser failed it: {e}"}
            r = r if isinstance(r, dict) else {"fail": f"the page answered {r!r}"}
            word = next((w for w in ("ok", "refused", "skip") if w in r), "fail")
            reason = r.get(word) or ""
            # An ok write is an ok only once agent-web's audit has a line for it.
            if word == "ok" and audit:
                try:
                    lines = host_run(AUDIT_TAIL).splitlines()
                    if not audited(lines, since, audit, slug, rid):
                        word, reason = "fail", f"the page said done, but actions.jsonl has no {audit}* line for {slug} or {rid}"
                except SystemExit as e:
                    word, reason = "fail", f"the page said done, but agent-web's audit could not be read ({e})"
            fails += word == "fail"
            print(walk_line(word, control, reason, png), flush=True)
        return 1 if fails else 0
    finally:
        if not rec.undo():
            print(f"agent-web-shot: --walk: {slug} or its row is left: see above", file=sys.stderr)
