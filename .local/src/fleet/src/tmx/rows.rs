//! `tmx rows` and `tmx pick` (Prefix+P): every world, session and window in one list, the view no
//! other tool gives, since choose-tree is server-scoped by construction. Everything worth knowing is
//! on the row (there is no preview pane): what each session runs and, from the fleet state, which
//! agent windows need you. Stranded rows come first: a session with no agent that no manifest
//! declares, or a live server with no manifest; nothing else will come back for those.
//!
//! A row is `server\tsession\twindow\tdisplay`. The picker folds it into a tree: one header per
//! world, its sessions shown when unfolded, the rows copied once to a temp dir so a fold reloads
//! without asking tmux again.

use super::{die, land, tm, worlds};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// The widest a row may be: the hub runs in an 80-column tmux pane (dashboards rule 11).
const ROW_WIDTH: usize = 80; // mechanism: the hub pane width
const SESSION_NAME_WIDTH: usize = 30; // mechanism: the name column of a row
const FAV_MARK: &str = "\u{2605} ";

/// The fleet state's view of every agent window, when it is fresh enough to trust.
#[derive(Default)]
pub struct Fleet {
    epoch: i64,
    /// target -> (bucket, idle minutes)
    state: HashMap<String, (String, i64)>,
    /// `server/session` of each agent window.
    sessions: HashSet<String>,
    /// A worker's target -> (name, topic).
    remote: BTreeMap<String, (String, String)>,
}

impl Fleet {
    /// The state file, unless it is older than the staleness bound or agent-panel could not read.
    pub fn load() -> Option<Fleet> {
        let file = fleet_base::env_set("FLEET_STATE_FILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| agent_core::paths::state_home().join("fleet/state.json"));
        let max = crate::core_cli::state::stale_secs().ok()?;
        Fleet::parse(
            &std::fs::read_to_string(file).ok()?,
            fleet_base::clock::now_f64() as i64,
            max,
        )
    }

    pub fn parse(text: &str, now: i64, max: i64) -> Option<Fleet> {
        let v = fleet_base::json::parse(text)?;
        if v.at("unreadable")
            .items()
            .iter()
            .any(|u| u.text() == "agent-panel")
        {
            return None;
        }
        let epoch = v.at("generated_epoch").as_f64().unwrap_or(0.0) as i64;
        if now - epoch > max {
            return None;
        }
        let mut f = Fleet {
            epoch,
            ..Default::default()
        };
        for s in v.at("sessions").items() {
            let target = s.at("target").text();
            if target.is_empty() {
                continue;
            }
            let idle = s.at("idle_min").as_f64().unwrap_or(0.0) as i64;
            f.state
                .insert(target.clone(), (s.at("bucket").text(), idle));
            f.sessions.insert(
                target
                    .rsplit_once(':')
                    .map_or(target.as_str(), |(a, _)| a)
                    .to_string(),
            );
            if target.contains('@') {
                let shepherd = s
                    .at("labels")
                    .items()
                    .iter()
                    .any(|l| l.text() == "shepherd");
                let name = if shepherd {
                    "shepherd".into()
                } else {
                    target.split_once('/').map_or("", |(_, r)| r).to_string()
                };
                f.remote.insert(target, (name, s.at("topic").text()));
            }
        }
        Some(f)
    }

    /// "<bucket> <idle>" for an agent window, empty for any other.
    fn col(&self, target: &str) -> String {
        match self.state.get(target) {
            Some((b, idle)) => format!("{b:<7} {:>3}", agent_core::fmt::idle_min(*idle)),
            None => String::new(),
        }
    }
}

/// `s` cut to `w` characters by its middle, so both a long name's start and its end show.
fn mid(s: &str, w: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= w {
        return s.to_string();
    }
    let head: String = c[..w - 11].iter().collect();
    let tail: String = c[c.len() - 10..].iter().collect();
    format!("{head}~{tail}")
}

fn row(srv: &str, sess: &str, win: &str, disp: &str) -> String {
    let d: String = if disp.chars().count() <= ROW_WIDTH {
        disp.to_string()
    } else {
        disp.chars().take(ROW_WIDTH - 1).chain(['~']).collect()
    };
    format!("{srv}\t{sess}\t{win}\t{d}")
}

/// A favourite's star in place of the row's two leading spaces.
fn fav(disp: String, on: bool) -> String {
    if on {
        format!("{FAV_MARK}{}", disp.get(2..).unwrap_or(""))
    } else {
        disp
    }
}

/// Per session, what its panes run, most common first: "nvim, zsh x2".
fn what_of(panes: &str) -> HashMap<String, String> {
    let mut n: HashMap<(String, String), usize> = HashMap::new();
    for l in panes.lines() {
        let (s, c) = l.split_once('\t').unwrap_or((l, ""));
        *n.entry((s.to_string(), c.to_string())).or_default() += 1;
    }
    let mut v: Vec<((String, String), usize)> = n.into_iter().collect();
    v.sort_by(|((s1, c1), n1), ((s2, c2), n2)| s1.cmp(s2).then(n2.cmp(n1)).then(c2.cmp(c1)));
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for ((s, c), k) in v {
        let c = c.split([' ', '\t']).next().unwrap_or("").to_string();
        out.entry(s)
            .or_default()
            .push(if k > 1 { format!("{c} x{k}") } else { c });
    }
    out.into_iter().map(|(s, w)| (s, w.join(", "))).collect()
}

/// A pane title less what says nothing: nvim's " - Nvim" suffix and claude's status glyph.
fn title(t: &str) -> String {
    let t = t.strip_suffix(" - Nvim").unwrap_or(t);
    match t.chars().next() {
        Some(c) if !(c.is_ascii_alphanumeric() || c == '~' || c == '/') => {
            match t.split_once(' ') {
                Some((_, rest)) => rest.to_string(),
                None => t.to_string(),
            }
        }
        _ => t.to_string(),
    }
}

/// The window rows of one world, per session, with each session's last agent column and title and
/// how many of its windows need you.
#[derive(Default)]
struct Windows {
    rows: HashMap<String, String>,
    col: HashMap<String, String>,
    title: HashMap<String, String>,
    need: HashMap<String, usize>,
}

fn windows(s: &str, fleet: &Fleet) -> Windows {
    let mut w = Windows::default();
    let fmt = "#{session_name}\t#{window_index}\t#{?#{==:#{window_name},},-,#{window_name}}\t#{window_active}\t#{pane_current_command}\t#{pane_title}";
    for l in tm::out(s, &["list-windows", "-a", "-F", fmt]).lines() {
        let f: Vec<&str> = l.splitn(6, '\t').collect();
        let get = |i: usize| f.get(i).copied().unwrap_or("");
        let (sess, idx) = (get(0), get(1));
        if idx.is_empty() {
            continue;
        }
        let mark = if get(3) == "1" { '*' } else { ' ' };
        let name = get(2);
        let name: String = if name.chars().count() > 16 {
            name.chars().take(15).chain(['~']).collect()
        } else {
            name.into()
        };
        let pt = title(get(5));
        let col = fleet.col(&format!("{s}/{sess}:{idx}"));
        if col.starts_with("NEEDS") {
            *w.need.entry(sess.into()).or_default() += 1;
        }
        let shown = if col.is_empty() { get(4) } else { &col };
        let disp = format!("      {idx:>2}{mark} {name:<16} {shown:<11} {pt}");
        w.rows
            .entry(sess.into())
            .or_default()
            .push_str(&(row(s, sess, idx, &disp) + "\n"));
        w.col.insert(sess.into(), col);
        w.title.insert(sess.into(), pt);
    }
    w
}

/// Every row, in picker order: notes, stranded, each world, workers' agents, fleet hosts.
pub fn all_rows() -> String {
    all_rows_with(Fleet::load())
}

/// What the rows of every world are read against: the fleet state (None when it is old), the
/// sessions some manifest declares, the clock and $HOME.
struct Ctx<'a> {
    fleet: Option<&'a Fleet>,
    declared: HashSet<String>,
    now: i64,
    home: String,
}

/// One session's line of its world.
enum Sess {
    /// No agent holds it and no manifest declares it.
    Stranded(String),
    /// Its row, then its window rows, and how many of its windows need you.
    Live(String, usize),
}

fn all_rows_with(fleet: Option<Fleet>) -> String {
    let known = land::known_servers();
    let fl = fleet.as_ref();
    let ctx = Ctx {
        fleet: fl,
        declared: match fl {
            Some(_) => worlds::declared().into_iter().map(|(n, _)| n).collect(),
            None => HashSet::new(),
        },
        now: fleet_base::clock::now_f64() as i64,
        home: fleet_base::var("HOME"),
    };
    let (mut body, mut stranded) = (String::new(), Vec::new());
    for s in land::all_servers() {
        body += &server_rows(&ctx, &s, known.contains(&s), &mut stranded);
    }
    let mut out = String::new();
    if fl.is_none() {
        out += &(row(
            "",
            "",
            "",
            "fleet state is old: no agent state, no stranded marks",
        ) + "\n");
    }
    if !stranded.is_empty() {
        out += &(row(
            "",
            "",
            "",
            &format!("STRANDED  {}  no agent, no manifest", stranded.len()),
        ) + "\n");
        stranded.iter().for_each(|r| out += &(r.clone() + "\n"));
    }
    out += &body;
    if let Some(f) = fl {
        out += &remote_rows(f);
    }
    out + &host_rows()
}

/// World `s`: its header row and its sessions' rows; a stranded session goes on `stranded`.
fn server_rows(ctx: &Ctx, s: &str, known: bool, stranded: &mut Vec<String>) -> String {
    let fmt = "#{session_name}\t#{session_windows}\t#{session_attached}\t#{session_path}\t#{session_created}\t#{session_activity}\t#{?@fav,1,0}";
    let sessions = tm::out(s, &["list-sessions", "-F", fmt]);
    let n = sessions.lines().count();
    if n == 0 {
        return row(s, "", "", &format!("{s}  not running")) + "\n";
    }
    let what = what_of(&tm::out(
        s,
        &[
            "list-panes",
            "-a",
            "-F",
            "#{session_name}\t#{pane_current_command}",
        ],
    ));
    let empty = Fleet::default();
    let w = windows(s, ctx.fleet.unwrap_or(&empty));
    let (mut rows, mut need) = (String::new(), 0);
    for line in sessions.lines() {
        match session_row(ctx, s, line, &what, &w) {
            Some(Sess::Stranded(r)) => stranded.push(r),
            Some(Sess::Live(r, k)) => {
                rows += &r;
                need += k;
            }
            None => {}
        }
    }
    let mut disp = format!("{s}  {n} {}", if n == 1 { "session" } else { "sessions" });
    if need > 0 {
        disp += &format!("  {need} need you");
    }
    if !known {
        disp += "  (no manifest)";
        if ctx.fleet.is_some() {
            stranded.push(row(s, "", "", &format!("  {s}  (no manifest)  stranded")));
        }
    }
    row(s, "", "", &disp) + "\n" + &rows
}

/// One `list-sessions` line of world `s`; None for a line with no name.
fn session_row(
    ctx: &Ctx,
    s: &str,
    line: &str,
    what: &HashMap<String, String>,
    w: &Windows,
) -> Option<Sess> {
    let x: Vec<&str> = line.splitn(7, '\t').collect();
    let get = |i: usize| x.get(i).copied().unwrap_or("");
    let sess = get(0);
    if sess.is_empty() {
        return None;
    }
    let (wins, att, starred) = (get(1), get(2) == "1", get(6) == "1");
    let num = |i: usize| get(i).parse::<i64>().unwrap_or(0);
    let wh = what.get(sess).map(String::as_str).unwrap_or("");
    if ctx.fleet.is_some_and(|f| {
        !f.sessions.contains(&format!("{s}/{sess}"))
            && num(4) <= f.epoch
            && !ctx.declared.contains(sess)
    }) {
        let disp = format!(
            "  {s}  {:<w$} {wh}  idle {}  stranded",
            mid(sess, SESSION_NAME_WIDTH),
            agent_core::fmt::idle_min((ctx.now - num(5)) / 60),
            w = SESSION_NAME_WIDTH
        );
        return Some(Sess::Stranded(row(s, sess, "", &fav(disp, starred))));
    }
    let col = w.col.get(sess).cloned().unwrap_or_default();
    let mut disp = if wins == "1" && !col.is_empty() {
        format!(
            "  {:<w$} {col}  {}",
            mid(sess, SESSION_NAME_WIDTH),
            w.title.get(sess).map(String::as_str).unwrap_or(""),
            w = SESSION_NAME_WIDTH
        )
    } else {
        let spath = agent_core::paths::tilde_in(Path::new(&ctx.home), Path::new(get(3)));
        format!(
            "  {:<13} {:<22} {wins:>2} win  {wh}",
            mid(sess, SESSION_NAME_WIDTH),
            mid(&spath, SESSION_NAME_WIDTH)
        )
    };
    if att {
        disp += "  (attached)";
    }
    let mut rows = row(s, sess, "", &fav(disp, starred)) + "\n";
    if wins != "1" {
        rows += w.rows.get(sess).map(String::as_str).unwrap_or("");
    }
    Some(Sess::Live(rows, w.need.get(sess).copied().unwrap_or(0)))
}

/// The agents on fleet workers, from the fleet state: a header per worker world, its agents under it.
fn remote_rows(f: &Fleet) -> String {
    // Sorted by session name, then window number: a byte sort of "name:win" puts agent-11 before agent-1.
    let mut keyed: Vec<(String, u8, String, u32, String)> = Vec::new();
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for (t, (name, topic)) in &f.remote {
        let Some((w, sess)) = t.split_once('/') else {
            continue;
        };
        let disp = format!(
            "  {:<w$} {}  {topic}",
            mid(
                if name.is_empty() { sess } else { name },
                SESSION_NAME_WIDTH
            ),
            f.col(t),
            w = SESSION_NAME_WIDTH
        );
        let (s, win) = sess.rsplit_once(':').unwrap_or((sess, sess));
        keyed.push((
            w.into(),
            1,
            s.into(),
            win.parse().unwrap_or(0),
            row(w, s, win, &disp),
        ));
        *count.entry(w.into()).or_default() += 1;
    }
    for (w, n) in count {
        let disp = format!(
            "{w}  {n} {}  (fleet worker)",
            if n == 1 { "agent" } else { "agents" }
        );
        keyed.push((w.clone(), 0, String::new(), 0, row(&w, "", "", &disp)));
    }
    keyed.sort();
    keyed.into_iter().map(|k| k.4 + "\n").collect()
}

/// A row per fleet host but this one, to open a login shell there.
fn host_rows() -> String {
    tm::peers()
        .iter()
        .filter(|h| !h.is_empty())
        .map(|h| row(&format!("ssh:{h}"), "", "", &format!("{h}  (fleet ssh)")) + "\n")
        .collect()
}

/// The scratch of the picker this verb runs under, as [`pick_fzf`] gave it.
fn pick_dir() -> Option<std::path::PathBuf> {
    fleet_base::env_set("TMX_PICK_DIR").map(Into::into)
}

/// tree-rows [query]: [`tree_rows_in`] the picker that runs this verb.
pub fn tree_rows(query: &str) -> String {
    pick_dir().map_or_else(String::new, |dir| tree_rows_in(&dir, query))
}

/// The rows of the picker whose scratch is `dir`, folded; a query shows every world unfolded.
fn tree_rows_in(dir: &std::path::Path, query: &str) -> String {
    let open: HashSet<String> = std::fs::read_to_string(dir.join("open"))
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect();
    let shown = |k: &str| !query.is_empty() || open.contains(k);
    let mark = |k: &str| if shown(k) { "- " } else { "+ " };
    let (mut out, mut tail, mut note, mut grp) =
        (String::new(), String::new(), String::new(), String::new());
    for l in std::fs::read_to_string(dir.join("rows"))
        .unwrap_or_default()
        .lines()
    {
        let f: Vec<&str> = l.split('\t').collect();
        let get = |i: usize| f.get(i).copied().unwrap_or("");
        let (srv, disp) = (get(0), get(3));
        if !srv.is_empty() && get(1).is_empty() && !disp.starts_with(' ') {
            grp = srv.to_string();
            if disp.ends_with(" not running") || srv.starts_with("ssh:") {
                out += &format!("{srv}\t\t\t  {disp}\t\n");
            } else {
                out += &format!("{srv}\t\t\t{}{disp}\t{srv}\n", mark(srv));
            }
        } else if srv.is_empty() && disp.starts_with("STRANDED") {
            grp = "STRANDED".into();
            tail += &format!("\t\t\t{}{disp}\tSTRANDED\n", mark("STRANDED"));
        } else if srv.is_empty() {
            note += &format!("{l}\t\n");
        } else if grp == "STRANDED" {
            if shown("STRANDED") {
                tail += &format!("{l}\t\n");
            }
        } else if shown(&grp) {
            out += &format!("{l}\t\n");
        }
    }
    out + &tail + &note
}

/// tree-fold <key>: fold or unfold a world, then the action fzf runs.
pub fn tree_fold(key: &str) -> String {
    let Some(dir) = pick_dir() else {
        return String::new();
    };
    if key.is_empty() {
        return String::new();
    }
    let f = dir.join("open");
    let Some(text) = fleet_store::store::read_or_set_aside(&f) else {
        return String::new();
    };
    let open: Vec<String> = text.lines().map(String::from).collect();
    let next: Vec<&String> = open.iter().filter(|k| *k != key).collect();
    let body = if next.len() < open.len() {
        next.iter().map(|k| format!("{k}\n")).collect::<String>()
    } else {
        open.iter()
            .chain([&key.to_string()])
            .map(|k| format!("{k}\n"))
            .collect()
    };
    // lossy: picker scratch; a fold not kept only leaves the row as it was
    let _ = agent_core::files::replace(&f, body);
    format!(
        "reload:{} tree-rows\n",
        agent_core::conf::shell_quote(&tm::own())
    )
}

/// tree-enter <key>: Enter on the STRANDED header folds it; on any other row it accepts.
pub fn tree_enter(key: &str) -> String {
    if key == "STRANDED" {
        return tree_fold(key);
    }
    "accept\n".into()
}

/// The text of a row verb: `rows`, or a picker's `tree-rows <query>`, `tree-enter <key>` or
/// `tree-fold <key>`.
pub fn text(verb: &str, arg: &str) -> String {
    match verb {
        "tree-rows" => tree_rows(arg),
        "tree-enter" => tree_enter(arg),
        "tree-fold" => tree_fold(arg),
        _ => all_rows(),
    }
}

/// pick: the tree in fzf, then go to the chosen row.
pub fn pick() -> i32 {
    if !tm::has_program("fzf") {
        return die("fzf not installed");
    }
    let dir = std::env::temp_dir().join(format!(
        "tmx-pick.{}.{}",
        std::process::id(),
        fleet_base::clock::now_f64() as u64
    ));
    if std::fs::create_dir_all(&dir).is_err() {
        return die("no temp dir");
    }
    let rows = all_rows();
    // lossy: picker scratch, gone with the picker; a row not kept is not shown
    let _ = std::fs::write(dir.join("rows"), &rows);
    // lossy: as above; no file reads as nothing open
    let _ = std::fs::write(dir.join("open"), "");
    if rows.is_empty() {
        let _ = std::fs::remove_dir_all(&dir);
        return die("no tmux servers are running");
    }
    let q = agent_core::conf::shell_quote(&tm::own());
    let choice = tm::fed(&mut pick_fzf(&dir, &q), &tree_rows_in(&dir, ""));
    // Before the hop: enter may exec tmux.
    let _ = std::fs::remove_dir_all(&dir);
    go_row(&choice)
}

/// The picker's fzf over the scratch `dir`, which the verbs its keys run read as `$TMX_PICK_DIR`.
fn pick_fzf(dir: &std::path::Path, q: &str) -> std::process::Command {
    let mut c = tm::fzf(
        "4",
        "worlds > ",
        "Enter/click: go there . Tab/right-click: fold or unfold a world . Esc: cancel",
    );
    for b in pick_binds(q) {
        c.args(["--bind", &b]);
    }
    c.env("TMX_PICK_DIR", dir);
    c
}

/// The picker's keys: Enter and a click go, Tab and a right-click fold, a search reloads; `q` is
/// this program, quoted.
fn pick_binds(q: &str) -> Vec<String> {
    let mut v: Vec<String> = [
        ("enter", "tree-enter"),
        ("left-click", "tree-enter"),
        ("tab", "tree-fold"),
        ("right-click", "tree-fold"),
    ]
    .iter()
    .map(|(key, verb)| format!("{key}:transform:{q} {verb} {{5}}"))
    .collect();
    v.push("double-click:ignore".into());
    v.push(format!("change:reload:{q} tree-rows {{q}}"));
    v
}

/// Go to the row fzf printed: a fleet host's shell, a worker's world, a world, a window or a session.
fn go_row(choice: &str) -> i32 {
    let f: Vec<&str> = choice.trim_end_matches('\n').split('\t').collect();
    if f.len() < 4 || f[0].is_empty() {
        return 0;
    }
    let (srv, sess, win) = (f[0], f[1], f[2]);
    if let Some(host) = srv.strip_prefix("ssh:") {
        land::open_ssh(host)
    } else if sess.is_empty() && srv.contains('@') {
        land::enter(srv, "last") // a worker's world: its most recent session, over ssh
    } else if sess.is_empty() {
        land::hop(srv) // a world row: resume where you were, starting it if down
    } else if !win.is_empty() {
        land::enter(srv, &format!("{sess}:{win}"))
    } else {
        land::enter(srv, sess)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{calls::Script, Scratch};

    #[test]
    fn a_long_name_keeps_its_start_and_end_and_a_row_its_width() {
        assert_eq!(mid("short", 30), "short");
        assert_eq!(
            mid("abcdefghijklmnopqrstuvwxyz0123456789", 30),
            "abcdefghijklmnopqrs~0123456789"
        );
        let r = row("hub", "", "", &"x".repeat(100));
        assert_eq!(r.split('\t').nth(3).unwrap().chars().count(), ROW_WIDTH);
        assert!(r.ends_with('~'));
    }

    #[test]
    fn what_a_session_runs_lists_the_commonest_first() {
        let w = what_of("a\tzsh\na\tnvim\na\tzsh\nb\tclaude --x\n");
        assert_eq!(w["a"], "zsh x2, nvim");
        assert_eq!(w["b"], "claude");
    }

    #[test]
    fn a_title_drops_the_nvim_suffix_and_a_status_glyph() {
        assert_eq!(title("notes.md - Nvim"), "notes.md");
        assert_eq!(title("\u{2733} Claude Code"), "Claude Code");
        assert_eq!(title("~/src"), "~/src");
    }

    #[test]
    fn a_stale_or_unreadable_fleet_state_is_not_trusted() {
        let t = r#"{"generated_epoch":100,"sessions":[{"target":"hub/a:1","bucket":"NEEDS","idle_min":90},{"target":"razer@lab/w:2","bucket":"WORKING","labels":["shepherd"],"topic":"t"}]}"#;
        assert!(Fleet::parse(t, 1000, 60).is_none());
        let f = Fleet::parse(t, 120, 60).unwrap();
        assert_eq!(f.col("hub/a:1"), "NEEDS    1h");
        assert!(f.sessions.contains("hub/a"));
        assert_eq!(f.remote["razer@lab/w:2"], ("shepherd".into(), "t".into()));
        assert!(Fleet::parse(
            r#"{"unreadable":["agent-panel"],"generated_epoch":120}"#,
            120,
            60
        )
        .is_none());
        let r = remote_rows(&f);
        assert!(
            r.starts_with(
                "razer@lab\t\t\trazer@lab  1 agent  (fleet worker)\nrazer@lab\tw\t2\t  shepherd"
            ),
            "{r}"
        );
    }

    #[test]
    fn rows_mark_a_session_no_agent_or_manifest_owns_as_stranded() {
        let (s, d) = (Script::new(), Scratch::new("rw"));
        s.env("TMUX_SERVERS_DIR", &d.0.join("m").display().to_string())
            .env("HOME", "/h")
            .env("TEST_LIVE", "hub")
            .clock(10_000);
        s.ok(
            "tmux -L hub list-sessions",
            "keep\t2\t1\t/h/src\t5\t9940\t0\nlost\t1\t0\t/h\t5\t9400\t1\n",
        )
        .ok("tmux -L lab list-sessions", "")
        .ok("list-panes", "keep\tnvim\nlost\tzsh\n")
        .ok(
            "list-windows",
            "keep\t1\tmain\t1\tnvim\tx - Nvim\nkeep\t2\t-\t0\tzsh\tz\nlost\t1\tz\t1\tzsh\tz\n",
        );
        let f = Fleet::parse(
            r#"{"generated_epoch":100,"sessions":[{"target":"hub/keep:1","bucket":"NEEDS"}]}"#,
            100,
            60,
        );
        let out = all_rows_with(f);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "\t\t\tSTRANDED  1  no agent, no manifest");
        assert!(
            lines[1].starts_with("hub\tlost\t\t\u{2605} hub  lost"),
            "{out}"
        );
        assert!(lines[1].ends_with("zsh  idle 10m  stranded"), "{out}");
        assert_eq!(lines[2], "hub\t\t\thub  2 sessions  1 need you");
        assert!(
            lines[3].starts_with("hub\tkeep\t\t  keep          ~/src"),
            "{out}"
        );
        assert!(lines[3].ends_with("(attached)"), "{out}");
        assert!(
            lines[4].starts_with("hub\tkeep\t1\t       1* main             NEEDS    0m x"),
            "{out}"
        );
        assert!(lines[5].contains("2  -                zsh"), "{out}");
        assert_eq!(lines[6], "lab\t\t\tlab  not running");
    }

    #[test]
    fn the_tree_folds_each_world_and_puts_stranded_and_notes_last() {
        let (s, d) = (Script::new(), Scratch::new("tr"));
        s.env("TMX_PICK_DIR", &d.0.display().to_string());
        let rows = "\t\t\tfleet state is old\n\t\t\tSTRANDED  1  x\nhub\tz\t\t  z  stranded\nhub\t\t\thub  1 session\nhub\ta\t\t  a\nlab\t\t\tlab  not running\nssh:razer\t\t\trazer  (fleet ssh)\n";
        std::fs::write(d.0.join("rows"), rows).unwrap();
        std::fs::write(d.0.join("open"), "").unwrap();
        assert_eq!(
            tree_rows(""),
            "hub\t\t\t+ hub  1 session\thub\nlab\t\t\t  lab  not running\t\nssh:razer\t\t\t  razer  (fleet ssh)\t\n\t\t\t+ STRANDED  1  x\tSTRANDED\n\t\t\tfleet state is old\t\n"
        );
        assert!(tree_fold("hub").starts_with("reload:"));
        assert!(tree_rows("").contains("- hub  1 session\thub\nhub\ta\t\t  a\t\n"));
        assert_eq!(tree_enter("STRANDED").split(':').next(), Some("reload"));
        assert!(tree_rows("").contains("- STRANDED  1  x\tSTRANDED\nhub\tz\t\t  z  stranded\t\n"));
        tree_fold("STRANDED");
        assert!(tree_rows("q").contains("- STRANDED  1  x\tSTRANDED\nhub\tz\t\t  z  stranded\t\n"));
        assert_eq!(tree_enter("hub"), "accept\n");
    }

    #[test]
    fn the_pickers_scratch_is_an_argument_here_and_a_variable_of_its_fzf() {
        let (_s, d) = (Script::new(), Scratch::new("trd"));
        std::fs::write(d.0.join("rows"), "hub\t\t\thub  1 session\nhub\ta\t\t  a\n").unwrap();
        std::fs::write(d.0.join("open"), "hub\n").unwrap();
        assert_eq!(tree_rows(""), "", "no picker runs this verb");
        assert_eq!(
            tree_rows_in(&d.0, ""),
            "hub\t\t\t- hub  1 session\thub\nhub\ta\t\t  a\t\n"
        );
        let c = pick_fzf(&d.0, "/t");
        let env: Vec<_> = c.get_envs().collect();
        assert_eq!(
            env,
            [("TMX_PICK_DIR".as_ref(), Some(d.0.as_os_str()))],
            "fzf alone carries it"
        );
    }

    #[test]
    fn the_picker_binds_enter_and_a_click_to_go_tab_and_a_right_click_to_fold() {
        let b = pick_binds("/t");
        for want in [
            "enter:transform:/t tree-enter {5}",
            "left-click:transform:/t tree-enter {5}",
            "tab:transform:/t tree-fold {5}",
            "right-click:transform:/t tree-fold {5}",
            "change:reload:/t tree-rows {q}",
        ] {
            assert!(b.iter().any(|x| x == want), "{want} not in {b:?}");
        }
    }
}
