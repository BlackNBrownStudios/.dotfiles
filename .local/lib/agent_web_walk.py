"""agent_web_walk: agent-web-shot --walk, a signed-in walk that drives agent-web's write controls on a
record it makes itself and says, per control, whether it ran or why not.

The record: one queue item, added held behind a far `at:` (WALK_HOLD) so dispatch can never start it,
and the story row agent-queue files for it. Only the human's add goes into the queue (agent-queue
pull_ok, lib/caller.sh caller_hand): any other caller's add is filed on the board instead, so the walk
refuses up front, writing nothing, unless `agent-panel caller` says kind human. On every exit path
(an error, Ctrl-C, SIGTERM or SIGHUP) the item is cancelled if still active and its row dropped.

The controls, in the order they run (return with a why closes the item, so it runs last):
  return-no-why  arm Return to board with no why: ok when Yes stays disabled and the input reads (required)
  bump           change the item's priority select: ok when the select keeps the new priority
  tag            the row's Tags... dialog on the Board, adding WALK_TAG: ok on "Tags saved."
  action-load    /api/action refused in this browser only, then restored: ok when the item's bar
                 says "Actions not read" with a Retry, and the Retry after the restore draws its buttons
  return-why     Return to board with a why: ok on the bar's "done."
Each prints one line, `<word> <control>[: <reason>]`, a tab, and its screenshot path. The word is
`ok`, `refused` (the page refused and said why) or `fail` (it showed neither, or showed the wrong
thing); any fail exits 1. An ok whose write has no line naming the item or row in agent-web's
~/.agent/audit/actions.jsonl (read on its host) is a fail too.

/api/action is read once a page, at load, and kept in localStorage (actbar.js abRead, query.js
keptWrite), so a fetch wrapped after the load can never show its not-read line: the walk refuses that
path at the network layer of its own Firefox, from Marionette's chrome context, before the load.
"""
import json
import os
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
CONTROLS = ("return-no-why", "bump", "tag", "action-load", "return-why")
# Which audit action an ok write leaves (hub-core audit names, prefix-matched: item.returned,
# queue.bumped, board.tagged).
AUDITED = {"return-why": "item.return", "bump": "queue.bump", "tag": "board.tag"}
# How long a control waits in the page for its outcome before it reads as shown nothing, under
# agent-web-shot's script timeout.
WAIT_MS = 15000
# The item and its row reach agent-web's host by store-sync and the notes sync, which no page event
# names, so the record's page is opened again at this cadence until it shows the record, bounded.
SEEN_EVERY_S, SEEN_TRIES = 5, 24


def walk_line(word, control, reason, png):
    """One control's line: `<word> <control>[: <reason>]<TAB><png>`."""
    return f"{word} {control}{': ' + reason if reason else ''}\t{png}"


def sh(argv, stdin=None):
    """Run argv here: (exit code, stdout, stderr)."""
    try:
        r = subprocess.run(argv, input=stdin, capture_output=True, text=True)
    except OSError as e:
        return 127, "", str(e)
    return r.returncode, r.stdout, r.stderr


def item_of(slug, run=sh):
    """The active item `slug` as list --json gives it, or None."""
    rc, out, _ = run(["agent-queue", "list", "--json", "--state", "active"])
    for line in out.splitlines() if rc == 0 else []:
        try:
            i = json.loads(line)
        except ValueError:
            continue
        if i.get("slug") == slug:
            return i
    return None


class Record:
    """The walk's own item and row: made by `make`, undone by `undo`, which every exit path runs."""

    def __init__(self, slug, run=sh):
        self.slug, self.run, self.row, self.added = slug, run, None, False

    def make(self):
        """Add the held item and read its row (`<board>:<id>`). Exits, having written nothing, when the
        caller is not the human; exits after undoing the add when the item has no row."""
        rc, out, _ = self.run(["agent-panel", "caller", "--json"])
        try:
            kind = json.loads(out).get("kind") if rc == 0 else None
        except ValueError:
            kind = None
        if kind != "human":
            sys.exit(f"agent-web-shot: --walk: refused setup: the caller is {kind or 'unknown'}, and only the human's add goes"
                     " into the queue (agent-queue pull_ok), so the walk would file a board row: run it from your own terminal")
        title = f"agent-web walk {self.slug}: a held item agent-web-shot --walk drives and removes"
        rc, out, err = self.run(["agent-queue", "add", "--project", WALK_PROJECT, "--priority", WALK_FROM, "--tags", WALK_HOLD,
                                 "--slug", self.slug, "--title", title,
                                 "Never run: agent-web-shot --walk made this item to drive agent-web's controls on, and removes it."])
        self.added = True
        if rc != 0:
            sys.exit(f"agent-web-shot: --walk: refused setup: agent-queue add exited {rc}: {(err or out).strip()}")
        i = item_of(self.slug, self.run)
        if not i:
            sys.exit(f"agent-web-shot: --walk: refused setup: agent-queue add wrote no active item {self.slug}")
        if not i.get("row"):
            sys.exit(f"agent-web-shot: --walk: refused setup: item {self.slug} has no story row (it went to the outbox)")
        self.row = i["row"]
        return self.row

    def undo(self):
        """Cancel the item if still active and drop its row; each step that fails is said on stderr
        with the command to finish it by hand. Returns True when nothing was left."""
        if not self.added:
            return True
        clean = True
        if item_of(self.slug, self.run):
            argv = ["agent-queue", "cancel", self.slug, "--as", "moot", "--why", WALK_WHY]
            rc, out, err = self.run(argv)
            if rc != 0:
                clean = False
                print(f"agent-web-shot: --walk: could not cancel {self.slug} ({(err or out).strip()}): run {' '.join(argv)}", file=sys.stderr)
        if self.row:
            board, _, rid = self.row.partition(":")
            argv = ["notes", "ptask", board, "--agent", "drop", rid, "--why", WALK_WHY]
            rc, out, err = self.run(argv)
            if rc != 0:
                clean = False
                print(f"agent-web-shot: --walk: could not drop row {self.row} ({(err or out).strip()}): run {' '.join(argv)}", file=sys.stderr)
        return clean


def _exit_on_signal(sig, _frame):
    raise SystemExit(128 + sig)


def audit_missing(lines, since, wants):
    """The controls in `wants` ({control: (action prefix, [names])}) with no audit line at or after
    `since` whose action starts with the prefix and whose text names one of the names."""
    seen = []
    for line in lines:
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if isinstance(e, dict) and e.get("at", 0) >= since and e.get("outcome", "ok") == "ok":
            seen.append((str(e.get("action", "")), line))
    return [c for c, (pre, names) in wants.items()
            if not any(a.startswith(pre) and any(n and n in text for n in names) for a, text in seen)]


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
"""

# The item's bar holding its rows' buttons (read) or the failed read's line (not read): true once there.
SEEN_ITEM = PRELUDE + r"""
until(() => bar() && (bar().querySelector("[data-abn]") || /Actions not read/.test(words(bar())))).then((b) => done(!!b));
"""

RETURN_NO_WHY = PRELUDE + r"""
(async () => {
  const go = await until(() => bar()?.querySelector('[data-abn="item-return"]'));
  if (!go) return { fail: `no Return to board on the item's bar (it reads "${words(bar())}")` };
  go.click();
  const yes = await until(() => bar()?.querySelector("[data-abgo]"));
  if (!yes) return { fail: "Return to board armed no confirm" };
  const why = bar().querySelector('[data-abin="why"]');
  if (!why) return { fail: "Return to board armed with no why input" };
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
  const line = await until(() => [...document.querySelectorAll("tr.jr")].find((tr) => [...tr.querySelectorAll("code")].some((c) => words(c) === rid)));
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
  return out.said ? (/Tags saved/.test(out.said) ? { ok: "" } : { fail: `Save tags said "${out.said}"` }) : out;
})().then(done);
"""

# The kept rows of /api/action go, so the next load reads them, and that read is the one refused.
DROP_KEPT_ACTIONS = r"""
for (const k of Object.keys(localStorage)) if (k.startsWith("aw:kept:") && k.endsWith(":/api/action")) localStorage.removeItem(k);
"""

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
  const go = await until(() => bar()?.querySelector('[data-abn="item-return"]'));
  if (!go) return { fail: `no Return to board on the item's bar (it reads "${words(bar())}")` };
  go.click();
  const box = await until(() => bar()?.querySelector('[data-abin="why"]'));
  if (!box) return { fail: "Return to board armed with no why input" };
  type(box, why);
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
    """The controls, driven in the scratch browser `m` on `base`; `ready(hash)` loads base/#hash fresh
    and waits for its drawn mark, `shoot(name)` saves the page and gives its path."""

    def __init__(self, m, base, rec, ready, shoot):
        self.m, self.base, self.rec, self.ready, self.shoot = m, base, rec, ready, shoot

    def js(self, script, *args):
        try:
            return self.m.cmd("WebDriver:ExecuteAsyncScript", script=script, args=[self.rec.slug, WAIT_MS, *args])["value"]
        except RuntimeError as e:
            return {"fail": f"the page script failed: {e}"}

    def open_item(self):
        """The item's page, opened again until agent-web shows it (store-sync has no event a page can
        await); False when it never did."""
        for n in range(SEEN_TRIES):
            self.ready(f"flow/{self.rec.slug}")
            if self.js(SEEN_ITEM) is True:
                return True
            if n + 1 < SEEN_TRIES:
                time.sleep(SEEN_EVERY_S)
        return False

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
        for n in range(SEEN_TRIES):  # the row reaches agent-web's host by the notes sync, as open_item
            self.ready(f"projects/all?q={rid}")
            r = self.js(TAG, rid, WALK_TAG)
            if not (isinstance(r, dict) and str(r.get("fail", "")).endswith("is not on the Board")) or n + 1 == SEEN_TRIES:
                break
            time.sleep(SEEN_EVERY_S)
        return r, self.shoot("tag")

    def action_load(self):
        self.m.cmd("WebDriver:ExecuteScript", script=DROP_KEPT_ACTIONS, args=[])
        self.chrome(BREAK)
        try:
            self.ready(f"flow/{self.rec.slug}")
            seen = self.js(NOT_READ)
            png = self.shoot("action-load")
        finally:
            self.chrome(UNBREAK)
        if "seen" not in seen:
            return seen, png
        r = self.js(RETRY)
        if "ok" in r:
            self.shoot("action-load-retried")
        return r, png

    def return_why(self):
        self.ready(f"flow/{self.rec.slug}")
        r = self.js(RETURN_WHY, WALK_WHY)
        return r, self.shoot("return-why")


def run_walk(m, base, ready, shoot, host_run, slug=None, run=sh):
    """Make the record, drive each control, print its line, check the audit, undo the record.
    Returns the exit code: 1 when any control failed."""
    slug = slug or "aw-walk-" + time.strftime("%y%m%d-%H%M%S")
    rec = Record(slug, run)
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, _exit_on_signal)
    since = int(time.time()) - 60  # the audit host's clock may run behind this one
    fails, oks = 0, []
    try:
        rec.make()
        walk = Walk(m, base, rec, ready, shoot)
        if not walk.open_item():
            print(walk_line("fail", "open", f"agent-web never showed item {slug} at {base}/#flow/{slug}", shoot("open")), flush=True)
            return 1
        for control in CONTROLS:
            r, png = getattr(walk, control.replace("-", "_"))()
            r = r if isinstance(r, dict) else {"fail": f"the page answered {r!r}"}
            word = "ok" if "ok" in r else "refused" if "refused" in r else "fail"
            fails += word == "fail"
            if word == "ok" and control in AUDITED:
                oks.append((control, png))
                continue
            print(walk_line(word, control, r.get(word) or "", png), flush=True)
        # An ok write is said once the audit has been read for it.
        if oks:
            try:
                lines = host_run("tail -n 2000 ~/.agent/audit/actions.jsonl").splitlines()
            except SystemExit as e:
                lines, why = None, str(e)
            names = [slug, rec.row.partition(":")[2]]
            missing = audit_missing(lines, since, {c: (AUDITED[c], names) for c, _ in oks}) if lines is not None else [c for c, _ in oks]
            for control, png in oks:
                if control not in missing:
                    print(walk_line("ok", control, "", png), flush=True)
                    continue
                fails += 1
                reason = (f"the page said done, but agent-web's audit could not be read ({why})" if lines is None else
                          f"the page said done, but actions.jsonl has no {AUDITED[control]}* line naming {slug} or {names[1]}")
                print(walk_line("fail", control, reason, png), flush=True)
        return 1 if fails else 0
    finally:
        if not rec.undo():
            print(f"agent-web-shot: --walk: {slug} or its row is left: see above", file=sys.stderr)
