//! `list`, `live`, `rows` and `show`: the registry and the running sessions as tables.

use super::reg::{self, chars, marker, Live};
use super::Env;
use crate::json::{self, Value};
use std::collections::BTreeSet;
use std::path::Path;

const DEFAULT_LIMIT: usize = 25; // limit(size): one screen of rows, as the bash printed
/// How far back the queue's credit of a session to a project is read.
const CREDIT_DAYS: u32 = 60; // mechanism: two months of items, past any open project's work

/// One registry row: an empty field reads `-`.
pub(crate) struct Row {
    pub id: String,
    pub updated: String,
    pub edits: String,
    pub project: String,
    pub transcript: String,
    pub prompt: String,
}

/// A cell as the table prints it, `-` when empty.
fn cell(s: String) -> String {
    crate::sessions::gitfacts::dash(&s).to_string()
}

/// What a jq `tostring` of a field gives: a string as it is, `null` for none.
fn tostring(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        x => x.text(),
    }
}

/// The session ids of the queue items credited to `project` (their `project`, as project_credit
/// sets it), read `CREDIT_DAYS` back.
fn credited(project: &str) -> BTreeSet<String> {
    let (_, out) = crate::code_and_out(
        std::process::Command::new("agent-queue")
            .args([
                "list",
                "--json",
                "--state",
                "all",
                "--since",
                &format!("{CREDIT_DAYS}d"),
            ])
            .stderr(std::process::Stdio::null()),
    );
    json::values(&out)
        .iter()
        .filter(|v| v.str_at("project") == project)
        .flat_map(|v| {
            v.str_at("sessions")
                .split(' ')
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// The registry lines of a scope: a project's own, or for a lab project that shares a repo's
/// checkout (project-map `repo`; it has no registry of its own, since a session registers under
/// the repo it ran in) that repo's lines of the sessions the queue credits to it.
fn scope(env: &Env, key: &str) -> Vec<Value> {
    let repo = if key == "--all" {
        String::new()
    } else {
        project_map::cached()
            .and_then(|r| r.tracker(key)?.get("repo")?.as_str().map(str::to_string))
            .unwrap_or_default()
    };
    let own = env.root.join(key).join("sessions.jsonl");
    let own_empty = std::fs::metadata(&own).map_or(true, |m| m.len() == 0);
    if !repo.is_empty() && repo != key && own_empty {
        let ids = credited(key);
        if ids.is_empty() {
            return Vec::new();
        }
        return reg::registry(env, &repo)
            .into_iter()
            .filter(|v| ids.contains(v.str_at("session_id")))
            .collect();
    }
    reg::registry(env, key)
}

/// A scope's rows, newest first.
pub(crate) fn rows_of(env: &Env, key: &str) -> Vec<Row> {
    let mut rows: Vec<Row> = scope(env, key)
        .iter()
        .map(|v| Row {
            id: cell(tostring(v.at("session_id"))),
            updated: cell(tostring(v.at("updated"))),
            edits: cell(tostring(v.at("edits"))),
            project: cell(v.str_at("project").to_string()),
            transcript: cell(v.str_at("transcript").to_string()),
            prompt: cell(one_line(v.str_at("first_prompt"))),
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(num(&r.updated)));
    rows
}

/// `s` with each run of newlines, tabs and returns one space, then each run of spaces one.
fn one_line(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = if matches!(c, '\n' | '\t' | '\r') {
            ' '
        } else {
            c
        };
        if !(c == ' ' && out.ends_with(' ')) {
            out.push(c);
        }
    }
    out
}

/// The leading number of `s`, as `sort -n` reads it; 0 for none.
fn num(s: &str) -> i64 {
    let d: String = s.chars().take_while(char::is_ascii_digit).collect();
    d.parse().unwrap_or(0)
}

/// The terminal's width: `$COLUMNS`, else `tput cols`, else 100, never under 60.
fn term_width() -> usize {
    let mut w = crate::var("COLUMNS");
    if w.is_empty() {
        w = crate::code_and_out(
            std::process::Command::new("tput")
                .arg("cols")
                .stderr(std::process::Stdio::null()),
        )
        .1
        .trim()
        .to_string();
    }
    w.parse::<usize>().unwrap_or(100).max(60) // mechanism: the narrowest table still readable
}

/// `list`'s options: the registry key, whether every project shows, live rows only, the row cap.
struct Opts {
    key: String,
    showall: bool,
    liveonly: bool,
    limit: usize,
}

impl Opts {
    fn parse(args: &[String]) -> Opts {
        let (mut scope_name, mut showall, mut liveonly) = (String::new(), false, false);
        let mut limit = DEFAULT_LIMIT.to_string();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--all" => showall = true,
                "--live" => liveonly = true,
                "-n" => {
                    limit = it
                        .next()
                        .cloned()
                        .unwrap_or_else(|| DEFAULT_LIMIT.to_string())
                }
                s if s.starts_with("--limit=") => limit = s["--limit=".len()..].to_string(),
                s if s.starts_with("-n") => limit = s[2..].to_string(),
                s => scope_name = s.to_string(),
            }
        }
        let limit = if !limit.is_empty() && limit.bytes().all(|b| b.is_ascii_digit()) {
            limit.parse().unwrap_or(DEFAULT_LIMIT)
        } else {
            DEFAULT_LIMIT
        };
        let key = if showall {
            "--all".to_string()
        } else if !scope_name.is_empty() {
            scope_name
        } else {
            project_map::project_for_path(&pwd())
        };
        Opts {
            key,
            showall,
            liveonly,
            limit,
        }
    }
}

pub(crate) fn list(env: &Env, args: &[String]) -> i32 {
    let o = Opts::parse(args);
    let mut rows = rows_of(env, &o.key);
    if rows.is_empty() {
        eprintln!("No registered sessions for '{}'.", o.key);
        return 0;
    }
    // mechanism: a project name's column
    let proj_w = if o.showall { 14 } else { 0 };
    // 8 id + 2 + 6 age + 2 + 5 edits + 2 + 6 live + 2 + 1, then the project's column and its gap
    let mut what_w = term_width().saturating_sub(34);
    if proj_w > 0 {
        what_w = what_w.saturating_sub(proj_w + 2);
    }
    let what_w = what_w.max(20); // mechanism: the narrowest WHAT still says something
    if proj_w > 0 {
        println!(
            "{:<8}  {:<6}  {:>5}  {:<6}  {:<proj_w$}  WHAT",
            "ID", "AGE", "EDITS", "LIVE", "PROJECT"
        );
    } else {
        println!(
            "{:<8}  {:<6}  {:>5}  {:<6}  WHAT",
            "ID", "AGE", "EDITS", "LIVE"
        );
    }
    if o.liveonly {
        add_unregistered(&mut rows);
    }
    let (shown, total) = print_rows(&rows, &o, proj_w, what_w);
    if !o.liveonly && total > shown {
        let hint = if o.showall {
            ""
        } else {
            " or --all for every project"
        };
        eprintln!(
            "\n  {} more - `sessions list -n {total}`{hint}",
            total - shown
        );
    }
    0
}

/// A session registers when it Stops, so one started this minute runs unregistered: for the live
/// view that is the row that matters, so it is made from the live state.
fn add_unregistered(rows: &mut Vec<Row>) {
    for l in reg::live() {
        if rows.iter().any(|r| r.id == l.id) {
            continue;
        }
        let cwd = if l.cwd.is_empty() {
            pwd()
        } else {
            l.cwd.clone()
        };
        rows.push(Row {
            id: l.id.clone(),
            updated: cell(l.start.clone()),
            edits: "-".into(),
            project: cell(project_map::project_for_path(&cwd)),
            transcript: "-".into(),
            prompt: "(running, not registered yet)".into(),
        });
    }
    rows.sort_by_key(|r| std::cmp::Reverse(num(&r.updated)));
}

/// Prints up to the cap of `rows` (live ones only under --live): how many it printed, of how many.
fn print_rows(rows: &[Row], o: &Opts, proj_w: usize, what_w: usize) -> (usize, usize) {
    let (mut shown, mut total) = (0, 0);
    for r in rows {
        let mark = marker(&r.id);
        if o.liveonly && mark.is_empty() {
            continue;
        }
        total += 1;
        if shown >= o.limit {
            continue;
        }
        shown += 1;
        let what = what_of(r);
        let what = if what.chars().count() > what_w {
            format!("{}...", chars(&what, what_w - 3))
        } else {
            what
        };
        let (id, age) = (chars(&r.id, 8), reg::age(&r.updated));
        if proj_w > 0 {
            println!(
                "{id:<8}  {age:<6}  {:>5}  {mark:<6}  {:<proj_w$}  {what}",
                r.edits, r.project
            );
        } else {
            println!("{id:<8}  {age:<6}  {:>5}  {mark:<6}  {what}", r.edits);
        }
    }
    (shown, total)
}

/// What a session was about, best name first: the name it set itself, its AI title, its prompt.
pub(crate) fn what_of(r: &Row) -> String {
    let name = reg::live_of_id(&r.id)
        .map(|l| l.name.clone())
        .unwrap_or_default();
    if !name.is_empty() {
        return name;
    }
    let t = (r.transcript != "-").then(|| Path::new(&r.transcript));
    let title = reg::ai_title(t);
    if !title.is_empty() {
        return title;
    }
    if r.prompt.is_empty() {
        "(no prompt recorded)".into()
    } else {
        r.prompt.clone()
    }
}

fn pwd() -> String {
    crate::env_set("PWD").unwrap_or_else(|| {
        std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default()
    })
}

/// Machine rows for the cockpit's agents panel, running sessions only (finished ones come from
/// `agent-usage rows`): `id status project branch started what kind`, kind headless for a
/// `claude -p` run nobody watches, else interactive. No token columns: a running session's usage
/// is incomplete, and a transcript scan per keystroke is too slow.
pub(crate) fn rows(env: &Env, args: &[String]) -> i32 {
    let mut a = args.iter().map(String::as_str);
    let mut want = a.next().unwrap_or("");
    if want == "--live" {
        want = a.next().unwrap_or("");
    }
    if want == "--live" {
        want = "";
    }
    for l in reg::live() {
        let proj = if l.cwd.is_empty() {
            String::new()
        } else {
            project_map::project_for_path(&l.cwd)
        };
        if !want.is_empty() && proj != want {
            continue;
        }
        println!("{}", row_line(env, l, &proj));
    }
    0
}

fn row_line(env: &Env, l: &Live, proj: &str) -> String {
    let t = reg::transcript_path(env, &l.id);
    let mut what = l.name.clone();
    if what.is_empty() {
        what = reg::ai_title(t.as_deref());
    }
    if what.is_empty() {
        what = reg::lookup(env, &l.id, "first_prompt");
    }
    let branch = t
        .as_deref()
        .and_then(|t| reg::last_branch(t, false))
        .unwrap_or_default();
    let kind = if matches!(l.entry.as_str(), "cli" | "") {
        "interactive"
    } else {
        "headless"
    };
    let what = chars(&cell(what).replace(['\n', '\t'], " "), 72);
    format!(
        "{}\t{}\t{}\t{}\t{}\t{what}\t{kind}",
        l.id,
        l.status,
        cell(proj.to_string()),
        cell(branch),
        if l.start.is_empty() { "0" } else { &l.start }
    )
}

/// Where a session got to, read straight out of its transcript and the registry: no model call.
pub(crate) fn show(env: &Env, want: &str) -> i32 {
    if want.is_empty() {
        return 0;
    }
    let Ok(id) = reg::resolve_id_quiet(env, want) else {
        println!("no such session: {want}");
        return 0;
    };
    let t = reg::transcript_path(env, &id);
    let mut proj = reg::lookup(env, &id, "project");
    let mut edits = reg::lookup(env, &id, "edits");
    let head = reg::lookup(env, &id, "head_commit");
    let mut title = reg::live_of_id(&id)
        .map(|l| l.name.clone())
        .unwrap_or_default();
    if title.is_empty() {
        title = reg::ai_title(t.as_deref());
    }
    if title.is_empty() {
        title = reg::lookup(env, &id, "first_prompt");
    }
    let dir = reg::session_cwd(env, &id);
    // An unregistered session carries no project or edit count; derive what can be.
    if proj.is_empty() && !dir.is_empty() {
        proj = project_map::project_for_path(&dir);
    }
    if edits.is_empty() {
        edits = "? (never registered)".into();
    }
    let mark = marker(&id);
    println!(
        "{}",
        if title.is_empty() {
            "(untitled)"
        } else {
            &title
        }
    );
    println!(
        "{}  {}  {}",
        chars(&id, 8),
        if proj.is_empty() { "?" } else { &proj },
        if mark.is_empty() { "closed" } else { mark }
    );
    let branch = t.as_deref().and_then(|t| reg::last_branch(t, true));
    match branch {
        Some(b) => println!("{}  [{b}]", reg::tilde(&dir)),
        None => println!("{}", reg::tilde(&dir)),
    }
    if !head.is_empty() {
        println!("{head}");
    }
    println!();
    if let Some(text) = t.as_deref().and_then(|t| std::fs::read_to_string(t).ok()) {
        show_transcript(&text);
    }
    println!("EDITS {}", if edits.is_empty() { "0" } else { &edits });
    0
}

/// `show`'s transcript part: the last ask, the PRs opened and the files touched.
fn show_transcript(text: &str) {
    let ask = text
        .lines()
        .rev()
        .find(|l| l.contains("\"type\":\"last-prompt\""))
        .and_then(json::parse)
        .map(|v| chars(&v.str_at("lastPrompt").replace('\n', " "), 400))
        .unwrap_or_default();
    if !ask.is_empty() {
        println!("LAST ASK\n  {ask}\n");
    }
    let prs: BTreeSet<String> = reg::quoted_values(text, "prUrl").into_iter().collect();
    if !prs.is_empty() {
        println!("PRs OPENED");
        for p in prs.iter().take(6) {
            // mechanism: a screen's worth of PRs
            println!("  {p}");
        }
        println!();
    }
    let files: BTreeSet<String> = reg::quoted_values(text, "trackingPath")
        .into_iter()
        .filter(|f| !f.is_empty())
        .collect();
    if !files.is_empty() {
        println!("FILES TOUCHED ({})", files.len());
        for f in files.iter().take(10) {
            // mechanism: a screen's worth of files
            println!("  {}", reg::tilde(f));
        }
        if files.len() > 10 {
            println!("  ... {} more", files.len() - 10);
        }
        println!();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_folds_breaks_and_runs_of_spaces() {
        assert_eq!(one_line("a\n\tb   c\r\nd"), "a b c d");
    }

    #[test]
    fn num_reads_a_leading_number() {
        assert_eq!(num("1700000000"), 1_700_000_000);
        assert_eq!(num("null"), 0);
        assert_eq!(num("-"), 0);
    }
}
