//! pr-viewer: open pull requests across the configured repos, grouped by repo. One `gh pr list`
//! per repo, live by design (the pr-state row: the store holds no review decision or checks), each
//! PR's CI read by `pr_ci`, the one reading fleet-sessions and agent-land share.

use crate::json::{self, Value};
use crate::panel::{self, G_ATTN, G_BUSY, G_IDLE, G_OK};
use crate::pr_ci;
use std::process::{Command, Stdio};

const PANEL: &str = "pr-viewer";

const USAGE: &str = "pr-viewer - open pull requests across the configured repos, grouped by repo.

Usage: pr-viewer [verb]

Verbs:
  --list        the rows, TSV, one per line: the data behind the picker
  --show <repo> <number>  one PR, as the preview and ctrl-d show it
  --help, -h    this text
  (no verb)     open the picker: enter opens in the browser, ctrl-d details, ctrl-r reload

Row format (TSV), machine columns first, display last:
  1 repo . 2 number . 3 url . 4 DISPLAY
A group header is a row whose repo column is literally `head`.

Config: PR_REPOS_CONF (default: .local/src/tmux/pr-repos.conf), one owner/repo per line,
`#` comments ignored. PR_LIMIT (50) and PR_TITLE_WIDTH (45) tune the list.
";

pub fn cli(args: &[String]) -> i32 {
    panel::ensure_local_bin();
    let get = |i: usize| args.get(i).map_or("", String::as_str);
    match get(0) {
        "" if args.is_empty() => pick(),
        "--list" => list(),
        "--show" => show(get(1), get(2)),
        "layout" => {
            println!("{}", panel::layout_next(PANEL));
            0
        }
        "-h" | "--help" => {
            crate::out(USAGE);
            0
        }
        v => fail(&format!("unknown verb: {v} (try --help)")),
    }
}

fn fail(msg: &str) -> i32 {
    panel::warn(PANEL, msg);
    1
}

fn hint(msg: &str) {
    let p = panel::palette();
    println!("{}  {msg}{}", p.dim, p.off);
}

/// The repo list: PR_REPOS_CONF, else pr-repos.conf in the checkout's tmux dir.
fn conf_path() -> std::path::PathBuf {
    if let Some(c) = crate::env_set("PR_REPOS_CONF") {
        return c.into();
    }
    let local = crate::front::local()
        .unwrap_or_else(|_| std::path::Path::new(&crate::var("HOME")).join(".local"));
    local.join("src/tmux/pr-repos.conf")
}

/// One owner/repo per line, `#` comments and blanks dropped; a malformed line warns and is
/// skipped, so one typo does not take the panel down.
fn repos(text: &str) -> (Vec<String>, Vec<String>) {
    let ok = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let l: String = line
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        match l.split_once('/') {
            _ if l.is_empty() => {}
            Some((o, r))
                if !o.is_empty() && !r.is_empty() && o.chars().chain(r.chars()).all(ok) =>
            {
                good.push(l)
            }
            _ => bad.push(l),
        }
    }
    (good, bad)
}

fn list() -> i32 {
    match rows() {
        Ok(r) => {
            crate::out(&r);
            0
        }
        Err(e) => fail(&e),
    }
}

/// Every configured repo's rows; Err for no gh, no credential or no repo to read.
fn rows() -> Result<String, String> {
    if crate::which("gh").is_none() {
        return Err("gh is not on PATH".into());
    }
    let mut auth = Command::new("gh");
    auth.args(["auth", "status"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if !crate::status(&mut auth).is_ok_and(|s| s.success()) {
        return Err("not authenticated with gh (run: gh auth login)".into());
    }
    let conf = conf_path();
    let text = std::fs::read_to_string(&conf).map_err(|_| {
        format!(
            "no repo config at {} (one owner/repo per line)",
            conf.display()
        )
    })?;
    let (good, bad) = repos(&text);
    for b in bad {
        panel::warn(PANEL, &format!("skipping malformed repo: {b}"));
    }
    if good.is_empty() {
        return Err(format!("no valid repos in {}", conf.display()));
    }
    let limit = crate::var_or("PR_LIMIT", "50");
    let width = crate::var_or("PR_TITLE_WIDTH", "45").parse().unwrap_or(45);
    let (set, now) = (pr_ci::Settings::from_env(), agent_core::now());
    let mut out = String::new();
    for repo in &good {
        let mut gh = Command::new("gh");
        gh.args(["pr", "list", "-R", repo, "--json"])
            .arg("number,title,createdAt,isDraft,reviewDecision,statusCheckRollup,url")
            .args(["--limit", &limit, "--state", "open"])
            .stderr(Stdio::null());
        let (rc, json) = crate::code_and_out(&mut gh);
        let prs = match json::parse(&json) {
            Some(v) if rc == 0 && !v.items().is_empty() => v,
            _ => continue,
        };
        let prs = pr_ci::list_with_ci(&prs, &set).unwrap_or_else(|_| {
            panel::warn(PANEL, &format!("could not read CI for {repo}"));
            prs
        });
        out.push_str(&repo_rows(repo, &prs, width, now));
    }
    Ok(out)
}

/// A coarse age of an ISO time: minutes, hours, days, weeks, then months; `?` unread.
fn age(iso: &str, now: i64) -> String {
    let Some(t) = crate::clock::iso_epoch(iso) else {
        return "?".into();
    };
    let s = (now - t).max(0);
    for (cut, div, unit) in [(3600, 60, "m"), (86400, 3600, "h"), (604800, 86400, "d")] {
        if s < cut {
            return format!("{}{unit}", s / div);
        }
    }
    match s < 2_592_000 {
        true => format!("{}w", s / 604800),
        false => format!("{}mo", s / 2_592_000),
    }
}

fn ci_glyph(ci: &str) -> &'static str {
    match ci {
        "FAIL" => G_ATTN,
        "PENDING" => G_BUSY,
        "PASS" => G_OK,
        _ => G_IDLE,
    }
}

fn review_glyph(decision: &str) -> &'static str {
    match decision {
        "APPROVED" => G_OK,
        "CHANGES_REQUESTED" => G_ATTN,
        "REVIEW_REQUIRED" => G_BUSY,
        _ => G_IDLE,
    }
}

/// The row's glyph: needs you over working over healthy (both), else idle.
fn combined(ci: &str, rev: &str) -> &'static str {
    let either = |g: &str| ci == g || rev == g;
    match () {
        _ if either(G_ATTN) => G_ATTN,
        _ if either(G_BUSY) => G_BUSY,
        _ if ci == G_OK && rev == G_OK => G_OK,
        _ => G_IDLE,
    }
}

/// A repo's header, with the roll-up of its rows' glyphs, then one row per PR.
fn repo_rows(repo: &str, prs: &Value, width: usize, now: i64) -> String {
    let p = panel::palette();
    let mut rows = Vec::new();
    for pr in prs.items() {
        let ci = pr
            .get("ci")
            .map_or("?", |c| ci_glyph(c.as_str().unwrap_or("")));
        let rev = review_glyph(pr.str_at("reviewDecision"));
        let draft = match pr.at("isDraft").truthy() {
            true => format!(" {}[draft]{}", p.dim, p.off),
            false => String::new(),
        };
        let title: String = pr.str_at("title").chars().take(width).collect();
        let num = match pr.at("number") {
            Value::Null => String::new(),
            n => n.text(),
        };
        let display = format!(
            "  {} #{num:<5} {title:<width$} {:>5}  [{ci} CI][{rev} Rev]{draft}",
            combined(ci, rev),
            age(pr.str_at("createdAt"), now)
        );
        let url = pr.str_at("url");
        rows.push((
            combined(ci, rev),
            format!("{repo}\t{num}\t{url}\t{display}\n"),
        ));
    }
    let sum: String = [G_ATTN, G_BUSY, G_OK]
        .into_iter()
        .filter(|g| rows.iter().any(|r| r.0 == *g))
        .collect();
    let mut out = format!(
        "head\t\t\t{}--- {repo} {sum} ({}) ---{}\n",
        p.sel,
        rows.len(),
        p.off
    );
    rows.into_iter().for_each(|r| out.push_str(&r.1));
    out
}

/// One PR's details, for the preview and ctrl-d alike; a header row shows nothing.
fn show(repo: &str, number: &str) -> i32 {
    if repo.is_empty() || repo == "head" || number.is_empty() {
        return 0;
    }
    if crate::which("gh").is_none() {
        hint("gh not on PATH");
        return 0;
    }
    let mut gh = Command::new("gh");
    gh.args(["pr", "view", number, "-R", repo])
        .stderr(Stdio::null());
    if !crate::status(&mut gh).is_ok_and(|s| s.success()) {
        hint(&format!("could not read {repo}#{number}"));
    }
    0
}

fn pick() -> i32 {
    if crate::which("fzf").is_none() {
        return fail("fzf is not on PATH");
    }
    let me = panel::me(PANEL);
    let layout = match panel::layout_args(PANEL, "stacked", &format!("{me} layout")) {
        Ok(l) => l,
        Err(e) => return fail(&e),
    };
    let mut args: Vec<String> = panel::FZF_BASE.iter().map(|s| s.to_string()).collect();
    args.extend([
        "--with-nth=4..".into(),
        "--prompt=pr > ".into(),
        "--header=enter=open in browser | ctrl-d=details | ctrl-r=reload | ctrl-u pgup/pgdn scroll\n".into(),
        format!("--bind=ctrl-r:reload({me} --list)"),
    ]);
    args.extend(layout);
    // ctrl-d (details) after the layout, so it wins over the shared half-page scroll.
    args.push(format!(
        "--bind=ctrl-d:execute({me} --show {{1}} {{2}} | less -R)"
    ));
    args.push(format!("--preview={me} --show {{1}} {{2}}"));
    let rows = match rows() {
        Ok(r) => r,
        Err(e) => return fail(&e),
    };
    let mut fzf = Command::new("fzf");
    fzf.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped());
    let Ok(mut child) = crate::spawn(&mut fzf) else {
        return fail("fzf would not start");
    };
    if let Some(mut w) = child.stdin.take() {
        let _ = std::io::Write::write_all(&mut w, rows.as_bytes());
    }
    let picked = child
        .wait_with_output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let f: Vec<&str> = picked.trim_end_matches('\n').split('\t').collect();
    let (repo, number, url) = (
        f[0],
        f.get(1).copied().unwrap_or(""),
        f.get(2).copied().unwrap_or(""),
    );
    if repo.is_empty() || repo == "head" || url.is_empty() {
        return 0;
    }
    let mut gh = Command::new("gh");
    gh.args(["pr", "view", number, "-R", repo, "--web"])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = crate::status(&mut gh);
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_577_836_800 + 3 * 86400; // 2020-01-04T00:00:00Z

    fn prs(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn the_config_skips_comments_blanks_and_malformed_lines() {
        let (good, bad) = repos("# c\n\nacme/widget   # trailing\nnot a repo!!\n a/b.c-d_e \n/x\n");
        assert_eq!(good, ["acme/widget", "a/b.c-d_e"]);
        assert_eq!(bad, ["notarepo!!", "/x"]);
    }

    #[test]
    fn age_steps_minutes_hours_days_weeks_months() {
        let at = |s: i64| age(&crate::clock::utc_z(NOW - s), NOW);
        assert_eq!(at(59), "0m");
        assert_eq!(at(3599), "59m");
        assert_eq!(at(3600), "1h");
        assert_eq!(at(86400), "1d");
        assert_eq!(at(604800), "1w");
        assert_eq!(at(2_592_000), "1mo");
        assert_eq!(age("never", NOW), "?");
    }

    #[test]
    fn needs_you_outranks_working_outranks_healthy() {
        assert_eq!(combined(G_ATTN, G_OK), G_ATTN);
        assert_eq!(combined(G_OK, G_ATTN), G_ATTN);
        assert_eq!(combined(G_BUSY, G_OK), G_BUSY);
        assert_eq!(combined(G_OK, G_OK), G_OK);
        assert_eq!(combined(G_OK, G_IDLE), G_IDLE);
        assert_eq!(combined("?", G_OK), G_IDLE);
    }

    #[test]
    fn rows_carry_machine_columns_first_and_a_rolled_up_header() {
        std::env::set_var("PANEL_NO_COLOR", "1");
        let v = prs(r#"[
          {"number":11,"title":"failing one","createdAt":"2020-01-01T00:00:00Z","isDraft":false,"reviewDecision":"","url":"https://x/11","ci":"FAIL"},
          {"number":22,"title":"pending one","createdAt":"2020-01-01T00:00:00Z","isDraft":true,"reviewDecision":"REVIEW_REQUIRED","url":"https://x/22","ci":"PENDING"},
          {"number":33,"title":"it's a \"quoted\" '); #","createdAt":"2020-01-01T00:00:00Z","isDraft":false,"reviewDecision":"APPROVED","url":"https://x/33","ci":"PASS"}]"#);
        let out = repo_rows("acme/widget", &v, 45, NOW);
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[0], "head\t\t\t--- acme/widget !~\u{2713} (3) ---");
        assert!(lines.iter().all(|l| l.split('\t').count() == 4));
        assert!(lines[1].starts_with("acme/widget\t11\thttps://x/11\t  ! #11    failing one"));
        assert!(lines[1].ends_with("   3d  [! CI][\u{b7} Rev]"));
        assert!(lines[2].contains("[~ CI][~ Rev] [draft]"));
        assert!(lines[3].contains("\u{2713} #33") && lines[3].contains("\"quoted\""));
    }

    #[test]
    fn a_pr_with_no_ci_reading_reads_question_mark_never_green() {
        std::env::set_var("PANEL_NO_COLOR", "1");
        let v = prs(r#"[{"number":1,"title":"t","reviewDecision":"APPROVED","url":"u"}]"#);
        let out = repo_rows("a/b", &v, 10, NOW);
        assert!(out.contains("[? CI][\u{2713} Rev]"));
        assert!(out.starts_with("head\t\t\t--- a/b  (1) ---"));
    }

    #[test]
    fn a_superseded_red_run_reads_green_and_a_queued_check_holds_red_back() {
        let set = pr_ci::Settings::default();
        let rerun = prs(r#"[{"statusCheckRollup":[
          {"workflowName":"ci","name":"Task line","conclusion":"FAILURE","status":"COMPLETED","detailsUrl":"https://github.com/a/b/actions/runs/100/job/1"},
          {"workflowName":"ci","name":"Task line","conclusion":"SUCCESS","status":"COMPLETED","detailsUrl":"https://github.com/a/b/actions/runs/101/job/2"}]},
          {"statusCheckRollup":[
          {"workflowName":"ci","name":"lint","conclusion":"FAILURE","status":"COMPLETED"},
          {"workflowName":"ci","name":"test","conclusion":null,"status":"QUEUED"}]}]"#);
        let v = pr_ci::list_with_ci(&rerun, &set).unwrap();
        assert_eq!(v.items()[0].str_at("ci"), "PASS");
        assert_eq!(v.items()[1].str_at("ci"), "PENDING");
    }
}
