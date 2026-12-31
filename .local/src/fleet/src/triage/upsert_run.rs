//! The board upsert's reads and writes: one pass that keeps exactly one open agent-board row per
//! key (board_upsert), under the one lock on filing rows, and the store ops bash calls it by. The
//! deciding is upsert.rs's.
//!
//! Each row is found by the cause marker fleet-bench files it with (board_keys::key_cause), never by
//! its title, so a row a person or the inbox triager retitled is still its key's row and keeps that
//! title (ar-9808). A cause group (triage_group) is filed under its lead (upsert::lead); each other
//! member is one detail line, and an open row a member had of its own is dropped as a dup of the
//! group's. A key with no open row but a closed one in the board feed's window is reopened, never
//! filed again (alertmanager-fleet was filed 27 times in 7 days, 2026-11-18), except an alarm below
//! #high, since a reopen skips the intake gate (ar-10988). An add passes its cause and key, so the
//! writer takes no other key's row for its near twin (ar-4296), and is --board-only: a red the
//! intake gate keeps as an improvement is refused (exit 6) and asked again next pass, never sent to
//! the outbox (ar-12242). One failed write is said and the pass goes on (ar-4064).

use super::upsert::{self, Closed, Row, State};
use super::{notes, WRITER};
use crate::bench::native::{self, conf};
use fleet_base::call::Call;
use fleet_base::json::{self, Value};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What a pass reads besides its rows: the board, the member lines (board_members, "id TAB key")
/// and the lock.
pub struct Ctx {
    pub board: String,
    pub members: String,
    pub lock: PathBuf,
    pub wait: u64,
}

impl Ctx {
    pub(super) fn from_env(members: String) -> Result<Ctx, String> {
        Ok(Ctx {
            board: conf::get("KPI_BOARD"),
            members,
            lock: PathBuf::from(conf::upsert_lock()),
            wait: u64::try_from(conf::whole("BENCH_UPSERT_LOCK_WAIT")?).unwrap_or(0),
        })
    }
}

/// A notes call's status, stdout and stderr; 127 when it could not start.
pub(super) fn call(args: &[&str], name: Option<&str>) -> (i32, String, String) {
    let argv = notes(args);
    let Some((prog, rest)) = argv.split_first() else {
        return (127, String::new(), String::new());
    };
    let mut cmd = Command::new(prog);
    cmd.args(rest).stdin(Stdio::null());
    if let Some(n) = name {
        cmd.env("AGENTCTL_NAME", n);
    }
    match fleet_base::output(&mut cmd) {
        Ok(o) => (
            crate::rc_of(o.status),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (crate::exec_rc(&e), String::new(), String::new()),
    }
}

/// A notes call whose stderr reaches this process's, as bash's left it.
fn loud(args: &[&str], name: Option<&str>) -> (i32, String, String) {
    let (rc, out, err) = call(args, name);
    eprint!("{err}");
    (rc, out, err)
}

/// The one process-wide lock on filing rows: two triage runs (the timed runner and a dispatch pass)
/// that both read before either added filed one key twice (45 same-day dup drops, ar-6078). The
/// human sheet's filing (promote_run.rs human) takes it too. Err is the line said and recorded.
pub fn lock(path: &Path, wait: u64) -> Result<File, String> {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let shown = path.display();
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|_| format!("cannot open the board upsert lock {shown}"))?;
    let held = || format!("board upsert lock {shown} held for {wait}s by another filer");
    match f.try_lock() {
        Ok(()) => return Ok(f),
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(_)) => return Err(held()),
    }
    match agent_core::files::flock_within(f, agent_core::files::Mode::Exclusive, wait) {
        Ok(Some(f)) => Ok(f),
        _ => Err(held()),
    }
}

/// board_key_rows of the board's agent lane, or of its human sheet with `sheet`.
pub(super) fn key_rows(board: &str, sheet: bool) -> Option<Vec<Row>> {
    let mut args = vec!["ptask", board];
    if !sheet {
        args.extend(["--owner", "agent"]);
    }
    args.extend(["list", "--all"]);
    let (rc, out, err) = call(&args, None);
    if !sheet {
        eprint!("{err}");
    }
    (rc == 0).then(|| upsert::rows(&out))
}

/// One pass: the rows it reads, what it did, and the lines it said (kept for a test to read).
struct Pass<'a> {
    ctx: &'a Ctx,
    board: Vec<Row>,
    human: Vec<Row>,
    closed: Vec<Closed>,
    bare: Vec<(String, String)>,
    state: State,
    said: Vec<String>,
}

impl Pass<'_> {
    fn say(&mut self, msg: String) {
        fleet_base::call::say(WRITER, &msg);
        self.said.push(msg);
    }

    /// upsert_edit: notes edited row `id` (Some(true)), wrote nothing as it held every detail
    /// (Some(false)), or failed, said (None).
    fn edit(&mut self, id: &str, key: &str, args: &[String]) -> Option<bool> {
        let mut a = vec![
            "ptask",
            self.ctx.board.as_str(),
            "--owner",
            "agent",
            "edit",
            id,
        ];
        a.extend(args.iter().map(String::as_str));
        let (rc, out, _) = loud(&a, None);
        if rc != 0 {
            self.say(format!("edit failed for {key}"));
            return None;
        }
        Some(!out.starts_with("already detailed"))
    }

    fn edited(&mut self, key: &str, r: Option<bool>) {
        match r {
            Some(true) => self.state.edited += 1,
            Some(false) => {}
            None => self.state.failed.push(key.to_string()),
        }
    }

    /// upsert_owned: an add of `key` refused with exit 3 is held by the live queue item that owns
    /// its cause (its line on stdout, ar-9810) or by the open row notes named on stderr; false,
    /// said, when it names neither, or names an unstarted copy on the human sheet (ar-6265).
    fn owned(&mut self, key: &str, out: &str, err: &str) -> bool {
        if !out.is_empty() {
            let item: Vec<&str> = out
                .lines()
                .map(|l| l.split('\t').nth(1).unwrap_or(l))
                .collect();
            self.say(format!(
                "{key}: live item {} owns its cause, so no new row",
                item.join("\n")
            ));
            return true;
        }
        let Some(id) = upsert::named_row(err) else {
            self.say(format!("{key}: the board took it for a twin of another open row and named none, so it has no row"));
            return false;
        };
        if upsert::marks(&self.human, &id) {
            self.say(format!("{key}: refused as a twin of {id}, an unstarted copy on the human sheet, so it has no agent row"));
            return false;
        }
        self.say(format!("triage: open row {id} covers {key}, so no new row"));
        true
    }

    /// upsert_split through `notes ptask propose`: the title and detail line, None when notes
    /// proposes none, or one the key no longer opens.
    fn split(&self, key: &str, text: &str) -> Option<(String, String)> {
        let head = upsert::head(text);
        let args = [
            "ptask",
            self.ctx.board.as_str(),
            "--owner",
            "agent",
            "propose",
            "--",
            head,
        ];
        let (rc, out, _) = loud(&args, None);
        let title = out.trim_end_matches('\n');
        (rc == 0).then(|| upsert::split(key, text, title)).flatten()
    }

    /// One row line: key, text, priority, route, members.
    fn row(&mut self, line: &str) {
        let f = fields(line);
        let (key, text, pri, more) = (f[0].as_str(), f[1].as_str(), f[2].as_str(), f[4].as_str());
        let mem = upsert::lead(
            &self.board,
            &self.closed,
            &self.ctx.members,
            key,
            text,
            more,
        );
        let (p, text) = (mem[0].0.clone(), mem[0].1.clone());
        let mut sym: Vec<String> = Vec::new();
        for (_, t) in &mem[1..] {
            sym.extend(["--detail".into(), t.clone()]);
        }
        let Some((mut text, split)) = self.split(&p, &text) else {
            self.say(format!("{p}: notes gave no title of the board's length that keeps its key, so it has no row"));
            self.state.failed.push(p);
            return;
        };
        let detail: Vec<String> = if split.is_empty() {
            Vec::new()
        } else {
            vec!["--detail".into(), split]
        };
        if crate::row_tags::tag_of(&text, "size").is_empty() {
            text.push_str(" #size/s");
        }
        let Some(c) = crate::board_keys::key_cause(&p) else {
            self.say(format!(
                "{p}: its key is longer than a cause notes takes, so it has no row"
            ));
            self.state.failed.push(p);
            return;
        };
        let keys: Vec<&str> = mem.iter().map(|(k, _)| k.as_str()).collect();
        let twins = upsert::twins(&self.board, &keys, &self.ctx.members);
        let (hid, have) = twins
            .first()
            .map(|t| (t.id.clone(), t.text.clone()))
            .unwrap_or_default();
        self.drop_twins(&p, &hid, &twins);
        if !have.is_empty() {
            self.refresh(&p, &hid, &have, &text, detail, sym);
            return;
        }
        self.file(&p, &c, &text, pri, &detail, &sym, &keys);
    }

    /// Files key `p` (cause `c`) that holds no open row: left alone when a person started it on the
    /// human sheet, else its closed row reopened (never for an alarm below #high, as a reopen skips the
    /// intake gate, ar-10988), else a new row.
    #[allow(clippy::too_many_arguments)]
    fn file(
        &mut self,
        p: &str,
        c: &str,
        text: &str,
        pri: &str,
        detail: &[String],
        sym: &[String],
        keys: &[&str],
    ) {
        // A key a person has started on the human sheet is theirs: an agent row filed here would make
        // triage_twins drop the row they are working (ar-6265).
        if upsert::started_on(&self.human, c) {
            self.say(format!("{p}: started on the human sheet, left there"));
            return;
        }
        if !(pri != "#high" && upsert::alarm(p)) {
            let id = self
                .closed
                .iter()
                .find(|r| r.cause == c && r.origin == WRITER)
                .map(|r| r.id.clone());
            if let Some(id) = id {
                if self.reopen(p, &id, text, detail, sym) {
                    return;
                }
            }
        }
        self.add(p, c, &format!("{text} {pri}"), pri, detail, sym, keys);
    }

    /// Drops each twin after the first (`hid`, the row kept) as its dup; one being done is left for
    /// triage.
    fn drop_twins(&mut self, p: &str, hid: &str, twins: &[upsert::Twin]) {
        for t in twins.iter().skip(1) {
            if t.doing {
                self.say(format!("{p}: open twin {} of {hid} left for triage", t.id));
                continue;
            }
            let args = [
                "ptask",
                self.ctx.board.as_str(),
                "--owner",
                "agent",
                "drop",
                t.id.as_str(),
                "--dup",
                hid,
            ];
            if loud(&args, None).0 == 0 {
                self.state.dropped += 1;
            } else {
                self.say(format!("could not drop {}, a twin of {hid} for {p}", t.id));
                self.state.failed.push(p.to_string());
            }
        }
    }

    /// The edit of `p`'s kept row `hid` (its text `have`): a new title and detail when the title moved
    /// or the row lacks its reason, else only the members' symptoms. A row someone retitled keeps
    /// their title: it is still this cause's row, and takes only new symptoms; a kept row's reason is
    /// no change.
    fn refresh(
        &mut self,
        p: &str,
        hid: &str,
        have: &str,
        text: &str,
        mut detail: Vec<String>,
        sym: Vec<String>,
    ) {
        let tag = upsert::reason(p, hid, &self.bare);
        let moved = || {
            fleet_base::ere::Ere::new(" #why/[a-z-]+").replace(have, "", false)
                != text.to_lowercase()
        };
        if have.starts_with(&p.to_lowercase()) && (!tag.is_empty() || moved()) {
            if !have.contains(", ") {
                detail.clear(); // a title split gave holds no ", ", so this row's rest is on its detail line
            }
            let mut args = vec!["--text".to_string(), format!("{text}{tag}")];
            args.extend(detail);
            args.extend(sym);
            let r = self.edit(hid, p, &args);
            self.edited(p, r);
        } else if !sym.is_empty() {
            let r = self.edit(hid, p, &sym);
            self.edited(p, r);
        }
    }

    /// Reopens closed row `id` for `key` with its text refreshed, less any #at/ hold it was closed
    /// with; false, said, when the reopen fails, so the key is filed as a new row.
    fn reopen(
        &mut self,
        key: &str,
        id: &str,
        text: &str,
        detail: &[String],
        sym: &[String],
    ) -> bool {
        let why = format!("fleet-bench: {key} red again");
        let args = [
            "ptask",
            self.ctx.board.as_str(),
            "reopen",
            id,
            "--why",
            why.as_str(),
            "--drop-hold",
        ];
        if loud(&args, None).0 != 0 {
            self.say(format!("could not reopen {id} for {key}: filing a new row"));
            return false;
        }
        let text = format!("{text}{}", upsert::reason(key, id, &self.bare));
        let mut args = vec![
            "ptask",
            self.ctx.board.as_str(),
            "--owner",
            "agent",
            "edit",
            id,
            "--text",
            text.as_str(),
        ];
        args.extend(detail.iter().chain(sym).map(String::as_str));
        if loud(&args, None).0 == 0 {
            self.state.reopened += 1;
        } else {
            self.say(format!("edit failed for reopened {key} ({id})"));
            self.state.failed.push(key.to_string());
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        key: &str,
        cause: &str,
        text: &str,
        pri: &str,
        detail: &[String],
        sym: &[String],
        keys: &[&str],
    ) {
        let why = upsert::why(key, pri);
        let mut args: Vec<&str> = vec![
            "ptask",
            self.ctx.board.as_str(),
            "--owner",
            "agent",
            "add",
            text,
        ];
        args.extend(detail.iter().chain(sym).map(String::as_str));
        if !why.is_empty() {
            args.extend(["--why", why]);
        }
        args.extend([
            "--origin",
            WRITER,
            "--cause",
            cause,
            "--key",
            key,
            "--board-only",
        ]);
        let (rc, out, err) = loud(&args, Some(WRITER));
        match rc {
            0 => self.state.added += 1,
            3 => {
                if self.owned(key, &out, &err) {
                    self.state.owned.extend(keys.iter().map(|k| k.to_string()));
                } else {
                    self.state.failed.push(key.to_string());
                }
            }
            // Any board refusal: the red waits for a later pass, and is no failure.
            6 => {
                self.say(format!("{key}: the board refused this row (its intake gate or a pause), so nothing was sent; the next pass asks again"));
                self.state.capped += 1;
            }
            4 => {
                let msg = match out.lines().find(|l| l.starts_with("inboxed earlier")) {
                    Some(held) => format!("{key}: held, notes says '{held}': it has no new row: a line for it waits in the outbox or was turned away"),
                    None => format!("{key}: sent to the outbox, where inbox-triage files it"),
                };
                self.say(msg);
            }
            _ => {
                self.say(format!("add failed for {key}"));
                self.state.failed.push(key.to_string());
            }
        }
    }
}

/// A row line's five fields as bash's `IFS=$'\t' read -r p text pri _ more` splits it: tab is IFS
/// whitespace, so a run of tabs is one separator, and the last field keeps the rest.
pub(super) fn fields(line: &str) -> [String; 5] {
    let mut out: [String; 5] = Default::default();
    let mut rest = line.trim_matches('\t');
    for slot in out.iter_mut().take(4) {
        let (f, r) = rest.split_once('\t').unwrap_or((rest, ""));
        *slot = f.to_string();
        rest = r.trim_start_matches('\t');
    }
    out[4] = rest.to_string();
    out
}

/// Why a pass wrote nothing at all: the lock (2) or an unreadable board (1).
pub enum Stop {
    Lock(String),
    Board(String),
}

/// board_upsert: files `rows` (key TAB text TAB priority[ TAB route TAB members], one a line), the
/// read of the board and every write one section under the lock; `profile` names the board feed's
/// profile (bench_profile), read only once the lock is held.
pub fn run(
    ctx: &Ctx,
    rows: &str,
    profile: &dyn Fn() -> String,
) -> Result<(State, Vec<String>), Stop> {
    let _held = lock(&ctx.lock, ctx.wait).map_err(Stop::Lock)?;
    let board = key_rows(&ctx.board, false)
        .ok_or_else(|| Stop::Board(format!("{} agent board unreadable", ctx.board)))?;
    let cache = std::env::var_os("BENCH_READ_CACHE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let feed = match crate::bench::sources_read::read_cached(
        cache.as_deref(),
        &native::words(&conf::get("BENCH_BOARD_CMD")),
    ) {
        (0, text) => json::parse(&text).unwrap_or_default(),
        _ => Value::Null,
    };
    let profile = profile();
    let mut pass = Pass {
        ctx,
        closed: upsert::closed(&feed, &ctx.board, &profile),
        bare: upsert::unreasoned(&feed, &ctx.board, &profile),
        board,
        human: Vec::new(),
        state: State::default(),
        said: Vec::new(),
    };
    match key_rows(&ctx.board, true) {
        Some(h) => pass.human = h,
        None => pass.say(format!(
            "{} human sheet unreadable: a row started there is not skipped this pass",
            ctx.board
        )),
    }
    for line in rows.lines().filter(|l| !l.trim_matches('\t').is_empty()) {
        pass.row(line);
    }
    Ok((pass.state, pass.said))
}

/// board_members of the board rows on stdin (board_key_rows lines): "id TAB key" for each member
/// detail line of an open fleet-bench row, from one `notes board --json --id` read. Err when that
/// read fails, so a caller keeps what it cannot read.
fn members(rows: &str) -> Result<String, String> {
    members_of(&upsert::key_lines(rows))
}

/// board_members of rows already read.
pub(super) fn members_of(rows: &[Row]) -> Result<String, String> {
    let ids: Vec<String> = rows
        .iter()
        .filter(|r| r.origin == WRITER)
        .filter_map(|r| r.id().map(str::to_string))
        .collect();
    if ids.is_empty() {
        return Ok(String::new());
    }
    let mut args = vec!["board", "--json"];
    for i in &ids {
        args.extend(["--id", i.as_str()]);
    }
    let (rc, out, _) = call(&args, None);
    let feed = (rc == 0)
        .then(|| json::parse(&out))
        .flatten()
        .ok_or("board-members: the board did not read")?;
    Ok(upsert::members(&feed)
        .iter()
        .map(|(id, k)| format!("{id}\t{k}\n"))
        .collect())
}

pub const OPS: [&str; 6] = [
    "board-upsert",
    "upsert-report",
    "upsert-why",
    "key-rows",
    "board-members",
    "upsert-rowless",
];

/// The members bash read (TRIAGE_MEMBERS), which it hands over in the environment.
pub(super) fn members_env() -> String {
    fleet_base::var("TRIAGE_MEMBERS")
}

/// The op's exit code; `c.op` is one of OPS.
pub fn op(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "board-upsert" => upsert_op(c),
        "upsert-report" => report_op(c),
        "upsert-why" => {
            fleet_base::call::put(upsert::why(c.word(0, "a key")?, c.word(1, "a priority")?));
            Ok(0)
        }
        "key-rows" => {
            fleet_base::call::put(&key_rows_of(
                &c.stdin_text()?,
                c.word(0, "a key")?,
                &members_env(),
            ));
            Ok(0)
        }
        "board-members" => {
            fleet_base::call::put(&members(&c.stdin_text()?)?);
            Ok(0)
        }
        _ => {
            let state = State::parse(&c.stdin_text()?)?;
            let (kind, raw, key) = (
                c.word(0, "a kind")?,
                c.word(1, "a raw line")?,
                c.word(2, "a key")?,
            );
            if let Some(l) = upsert::rowless(kind, raw, key, &state.owned) {
                fleet_base::call::say(WRITER, &l);
            }
            Ok(0)
        }
    }
}

/// board_upsert in process: the pass's state; Err(status) after saying why and recording FAILED,
/// 2 when the lock is held (with that state, its one failure), 1 when the board did not read.
pub(super) fn upsert_rows(ctx: &Ctx, rows: &str) -> Result<State, (i32, Option<State>)> {
    match run(ctx, rows, &native::profile) {
        Ok((state, _)) => Ok(state),
        Err(Stop::Lock(why)) => {
            fleet_base::call::say(WRITER, &why);
            native::outcome("FAILED", &why);
            let state = State {
                failed: vec![why],
                ..State::default()
            };
            Err((2, Some(state)))
        }
        Err(Stop::Board(why)) => {
            native::outcome("FAILED", &why);
            Err((1, None))
        }
    }
}

/// board-upsert: the pass's state on stdout; 2 when the lock is held (that state's one failure),
/// 1 when the board did not read.
fn upsert_op(c: &Call) -> Result<i32, String> {
    let ctx = Ctx::from_env(members_env())?;
    match upsert_rows(&ctx, &c.stdin_text()?) {
        Ok(state) => {
            fleet_base::call::emit(state.to_json());
            Ok(0)
        }
        Err((rc, state)) => {
            if let Some(state) = state {
                fleet_base::call::emit(state.to_json());
            }
            Ok(rc)
        }
    }
}

/// upsert_report in process: says the pass's lines for `rows` and records its outcome; 1 when a
/// write failed.
pub(super) fn report_rows(state: &State, rows: &str, more: &str, part: &str) -> i32 {
    let due = rows.lines().filter(|l| !l.is_empty()).count();
    let (said, verdict, words) = upsert::report(state, due, more, part);
    for l in &said {
        fleet_base::call::say(WRITER, l);
    }
    native::outcome(verdict, &words);
    i32::from(verdict == "FAILED")
}

/// upsert-report: says the pass's lines and records its outcome; 1 when a write failed.
fn report_op(c: &Call) -> Result<i32, String> {
    let state = State::parse(&c.stdin_text()?)?;
    Ok(report_rows(
        &state,
        c.flag("--rows").unwrap_or(""),
        c.flag("--more").unwrap_or(""),
        c.flag("--part").unwrap_or(""),
    ))
}

/// key-rows: the board_key_rows lines of `input` that are `key`'s, as bash wrote them.
pub(super) fn key_rows_of(input: &str, key: &str, members: &str) -> String {
    let lines: Vec<&str> = input.lines().filter(|l| !l.is_empty()).collect();
    let board = upsert::key_lines(input);
    // key_lines keeps one row a line, so a row's place in `board` is its line's
    upsert::key_rows(&board, key, members)
        .iter()
        .filter_map(|r| board.iter().position(|b| std::ptr::eq(b, *r)))
        .map(|i| format!("{}\n", lines[i]))
        .collect()
}
