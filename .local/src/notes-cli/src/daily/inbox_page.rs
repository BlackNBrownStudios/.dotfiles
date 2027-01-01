//! The inbox status page (`status/inbox.md`): what the intake chain did with each line today,
//! what waits on the human, the open decisions and the triage score, published by `notes today`,
//! `notes ingest page` and a report filed or read.

use super::*;
use chrono::NaiveDate;

/// The inbox page, its score read only when the page will be published ([`inbox_present`]).
fn inbox_page(p: &Profile) -> status::Page {
    inbox_page_scored(p, true)
}

/// The inbox page with the triage score read fresh from judge-eval and kept in
/// [`score_cache`], or, when `fresh` is false, the score the last fresh read kept, so a
/// report filed or read does not wait on judge-eval.
fn inbox_page_scored(p: &Profile, fresh: bool) -> status::Page {
    let cache = score_cache(p);
    let score = match (inbox_present(p), fresh) {
        (false, _) => None,
        (true, true) => {
            let s = triage_score(p, JUDGE_EVAL_BIN, JUDGE_EVAL_TIMEOUT);
            // lossy: a cache; the next page asks for the score again.
            let _ = fs::write(&cache, s.as_deref().unwrap_or_default());
            s
        }
        (true, false) => fs::read_to_string(&cache)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    };
    inbox_page_in(p, &all_project_dirs(), score.as_deref())
}

/// The triage score the last fresh inbox page read, next to the chain event log.
fn score_cache(p: &Profile) -> PathBuf {
    crate::ingest::path(p).with_file_name("inbox-triage-score")
}

/// The one scorer of every runner lane, inbox-triage's included (`~/.local/src/docs/judges.md`).
const JUDGE_EVAL_BIN: &str = "judge-eval";
/// A timeout guard: judge-eval reads in about 4s (2026-11-22), and a stuck one must not hold
/// the page or the sweep step; `notes report add` and `read` reuse the kept score.
const JUDGE_EVAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// inbox-triage's 7d score as `<bin> inbox-triage --json` words it in its `score_7d`, the cell
/// agent-web's Workers table shows: `<text> (<title>)`, such as `87% untouched (7d, 407 of 470
/// right, 283 pending, triage-untouched)`. judge-eval reads `p`'s record (`NOTES_PROFILE`).
/// None, with the reason on stderr, when judge-eval gives no such cell within `limit`: the page
/// then shows no score rather than one counted a second way.
fn triage_score(p: &Profile, bin: &str, limit: std::time::Duration) -> Option<String> {
    let why = match read_bounded(
        std::process::Command::new(bin)
            .args(["inbox-triage", "--json"])
            .env("NOTES_PROFILE", &p.name),
        limit,
    ) {
        Ok(out) => {
            let cell = serde_json::from_slice::<serde_json::Value>(&out)
                .ok()
                .and_then(|v| {
                    v.get("agents")?
                        .as_array()?
                        .iter()
                        .find(|a| a.get("agent").and_then(|n| n.as_str()) == Some("inbox-triage"))?
                        .get("score_7d")
                        .cloned()
                });
            let field = |k: &str| cell.as_ref()?.get(k)?.as_str().map(str::to_string);
            match (field("text"), field("title")) {
                (Some(text), Some(title)) => return Some(format!("{text} ({title})")),
                _ => format!("{bin} inbox-triage --json gave no score_7d"),
            }
        }
        Err(why) => why,
    };
    eprintln!("(no triage score on the inbox page: {why})");
    None
}

/// `cmd`'s stdout once it exits 0, its stderr passed through; killed past `limit`.
fn read_bounded(
    cmd: &mut std::process::Command,
    limit: std::time::Duration,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = fleet_base::spawn(cmd.stdout(std::process::Stdio::piped()))
        .map_err(|e| format!("{name}: {e}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let Ok(out) = rx.recv_timeout(limit) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("{name} gave no answer in {}s", limit.as_secs()));
    };
    match child.wait() {
        Ok(st) if st.success() => Ok(out),
        Ok(st) => Err(format!("{name} exited {st}")),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// What the intake sweep did on one day and what still waits, read from the record, the outbox
/// and the sheets. [`collect_inbox`] fills it; [`render_inbox`] turns it into the page and
/// reads nothing.
struct InboxDay {
    today: String,
    /// The day's intake events, the record's order.
    events: Vec<crate::ingest::Event>,
    filed: usize,
    joined: usize,
    planned: usize,
    added: usize,
    moved: usize,
    left: usize,
    refused: usize,
    dropped: Result<usize>,
    /// Each ask intake made of the human, once per text.
    asks: Vec<InboxAsk>,
    /// What intake last did with each outbox line it did not file (`refused` or `not filed`),
    /// and why, by the line's text.
    outbox_why: std::collections::HashMap<String, (&'static str, String)>,
    /// The outbox lines, once per text, oldest first.
    waiting: Vec<crate::sheet::InboxLine>,
    /// Today's quick-captures, as page heads.
    captures: Vec<String>,
    /// Each sheet's `## Inbox` that holds lines: (project, count).
    inboxes: Vec<(String, usize)>,
    links: InboxLinks,
    reports: Vec<String>,
    decisions: Vec<String>,
}

impl InboxDay {
    /// What waits (the outbox plus every sheet's `## Inbox`, the count `board --json` carries as
    /// `.inbox`) and how much of it is the outbox, for the page's stat line.
    fn waiting_words(&self) -> String {
        let sheets: usize = self.inboxes.iter().map(|(_, n)| n).sum();
        format!(
            "{} waiting ({} in the outbox)",
            self.waiting.len() + sheets,
            self.waiting.len()
        )
    }
}

/// Each project's sheet, as the wikilink target.
type InboxLinks = std::collections::HashMap<String, String>;

/// One ask intake made of the human: `i` is the event's place in the record.
struct InboxAsk {
    i: usize,
    at: String,
    from: String,
    text: String,
    /// The ask's id: answer it there and the line files itself.
    id: String,
}

/// Project `n` as a link to its sheet; as written when it has none.
fn inbox_name(links: &InboxLinks, n: &str) -> String {
    match links.get(n) {
        Some(s) => format!("[[{s}|{n}]]"),
        None => n.to_string(),
    }
}

/// Each project's sheet, keyed by project. A name that two dirs share is read from the first.
fn inbox_sheets(dirs: &[(String, PathBuf)]) -> std::collections::HashMap<String, PathBuf> {
    let mut sheets = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for (n, d) in dirs.iter().filter(|(n, _)| seen.insert(n.as_str())) {
        if let Some(s) = crate::project_tasks::task_sheet(d) {
            sheets.insert(n.clone(), s);
        }
    }
    sheets
}

/// The day's intake counts and what intake asked, left and refused, from the record's events.
fn tally_intake(day: &mut InboxDay) {
    // A line a later sweep leaves, refuses or asks again counts once: each set holds
    // (where, text).
    let mut left_lines: std::collections::HashSet<(&str, &str)> = Default::default();
    let mut refused_lines = left_lines.clone();
    let mut asked: std::collections::HashSet<&str> = Default::default();
    let events = &day.events;
    for (i, ev) in events.iter().enumerate() {
        match ev.action.as_str() {
            "moved" => {
                let filed_later = |e: &crate::ingest::Event| {
                    matches!(e.action.as_str(), "filed" | "dup")
                        && e.from == ev.to
                        && e.text == ev.text
                };
                if !events[i + 1..].iter().any(filed_later) {
                    day.moved += 1;
                }
            }
            "filed" => day.filed += 1,
            "dup" => day.joined += 1,
            "added" if session_intake(ev) => day.added += 1,
            "planned" => day.planned += 1,
            "refused" => {
                refused_lines.insert((&ev.from, &ev.text));
                if ev.from == "outbox" {
                    day.outbox_why.insert(
                        ev.text.clone(),
                        (
                            "refused",
                            ev.why.clone().unwrap_or_else(|| "no reason given".into()),
                        ),
                    );
                }
            }
            "left" => {
                left_lines.insert((&ev.from, &ev.text));
                if ev.from == "outbox" {
                    day.outbox_why.insert(
                        ev.text.clone(),
                        (
                            "not filed",
                            ev.why.clone().unwrap_or_else(|| "no reason given".into()),
                        ),
                    );
                }
            }
            "asked" if asked.insert(&ev.text) => day.asks.push(InboxAsk {
                i,
                at: ev.ts.get(11..16).unwrap_or("--:--").to_string(),
                from: ev.from.clone(),
                text: ev.text.clone(),
                id: ev.why.clone().unwrap_or_default(),
            }),
            _ => {}
        }
    }
    (day.left, day.refused) = (left_lines.len(), refused_lines.len());
}

/// Today's quick-captures: the bullet lines in `captures/<today>.md` outside its `## Dropped`,
/// each with a short `(sess <id>)` suffix when it carried a session marker.
fn inbox_captures(p: &Profile, today: &str) -> Vec<String> {
    let content = fs::read_to_string(p.captures.join(format!("{today}.md"))).unwrap_or_default();
    let lines: Vec<&str> = content.lines().collect();
    let gone = md::section_span(&lines, crate::line_store::DROPPED).unwrap_or(0..0);
    lines
        .iter()
        .enumerate()
        .filter(|(i, l)| !gone.contains(i) && l.trim_start().starts_with("- "))
        .map(|(_, l)| *l)
        .filter_map(|line| {
            let core = inbox_core(line)?;
            let suffix = md::comment_marker(line, "session")
                .map(|id| format!(" (sess {})", id.split('-').next().unwrap_or(&id)))
                .unwrap_or_default();
            Some(format!("captured: {core}{suffix}"))
        })
        .collect()
}

/// Every read the inbox page needs for today: the record, the outbox, the captures, the
/// sheets, the reports and the open decisions. Each project is found in `dirs` (name, dir).
fn collect_inbox(p: &Profile, dirs: &[(String, PathBuf)]) -> InboxDay {
    let today_date = Local::now().date_naive();
    let today = today_date.format("%Y-%m-%d").to_string();
    // The queue, dispatch and land steps share the record but are not intake.
    // Other hosts' admissions too (razer-laptop runs inbox-triage), as `notes log` shows them.
    let mut events = crate::ingest::fleet_day(p, &today);
    events.retain(crate::ingest::Event::is_intake);
    let sheets = inbox_sheets(dirs);
    let links: InboxLinks = sheets
        .iter()
        .map(|(k, s)| (k.clone(), config::wikilink(&p.vault, s)))
        .collect();
    let waiting = crate::waiting::outbox(p);
    // Each sheet's `## Inbox` that holds lines.
    let inboxes: Vec<(String, usize)> = dirs
        .iter()
        .map(|(n, d)| (n.clone(), crate::waiting::sheet_lines(d).len()))
        .filter(|(_, count)| *count > 0)
        .collect();
    let mut day = InboxDay {
        dropped: dropped_today(p, &sheets, today_date),
        captures: inbox_captures(p, &today),
        reports: crate::report::inbox_lines(p, today_date),
        decisions: decisions(dirs, &|n| inbox_name(&links, n)),
        today,
        events,
        filed: 0,
        joined: 0,
        planned: 0,
        added: 0,
        moved: 0,
        left: 0,
        refused: 0,
        asks: Vec::new(),
        outbox_why: Default::default(),
        waiting,
        inboxes,
        links,
    };
    tally_intake(&mut day);
    day
}

/// The inbox status page: the reports filed for the human, what waits on them, and what the
/// intake sweep did today, counted. `notes log` keeps every line and where it went.
///
/// - Reports (first): the report stream, [`crate::report::inbox_lines`].
/// - Needs you: each line still in the outbox, once, with intake's latest why when it left the
///   line unfiled (`in the outbox, not filed: <line>`); each ask intake made of the human; and
///   today's quick-captures (the bullet lines in `captures/<today>.md`, each with a short
///   `(sess <id>)` suffix when it carried a session marker, so it links back via `claude -r`).
///   A line intake left that is no longer in the outbox, and a write intake refused, are
///   intake's own, so they are counted and never listed here.
/// - Handled today: one line counting what intake filed, joined, planned, added and moved.
/// - Waiting in project inboxes: each sheet whose `## Inbox` holds lines, with the count.
///
/// Each project is found in `dirs` (project name, dir). The stat line ends with `score`, the
/// triage lane's score from [`triage_score`], when there is one.
fn inbox_page_in(p: &Profile, dirs: &[(String, PathBuf)], score: Option<&str>) -> status::Page {
    render_inbox(&collect_inbox(p, dirs), score)
}

/// The Needs you rows from the outbox: each line once, with intake's why when it left it.
/// A line intake asked about is listed once, as its ask.
fn outbox_rows(day: &InboxDay) -> Vec<status::Row> {
    let asked: std::collections::HashSet<&str> = day.asks.iter().map(|a| a.text.as_str()).collect();
    let waiting = day.waiting.iter().enumerate();
    waiting
        .filter(|(_, l)| !asked.contains(l.text.as_str()))
        .map(|(i, l)| {
            let (head, detail) = match day.outbox_why.get(l.text.as_str()) {
                Some((verb, why)) => (
                    format!("in the outbox, {verb}: {}", l.text),
                    vec![("why".to_string(), why.to_string())],
                ),
                None => (format!("waiting in the outbox: {}", l.text), vec![]),
            };
            status::Row {
                attention: true,
                sort: (0, format!("o{i:04}")),
                head,
                detail,
            }
        })
        .collect()
}

/// Count the synced store entries, including drops another host made without a local event.
fn dropped_today(
    p: &Profile,
    sheets: &std::collections::HashMap<String, PathBuf>,
    today: NaiveDate,
) -> Result<usize> {
    let count = |text: &str| {
        crate::line_store::dropped(text)
            .iter()
            .filter(|d| d.on == Some(today))
            .count()
    };
    let mut total = 0;
    for path in std::iter::once(&p.outbox).chain(sheets.values()) {
        match fs::read_to_string(path) {
            Ok(text) => total += count(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        }
    }
    for (_, content) in crate::inbox::files(p)? {
        total += count(&content);
    }
    Ok(total)
}

fn dropped_row(day: &InboxDay) -> status::Row {
    let count = match &day.dropped {
        Ok(n) => n.to_string(),
        Err(e) => format!("not read ({e:#})"),
    };
    row(false, 0, format!("dropped today: {count}; list: `notes outbox dropped`, `notes ptask <project> inbox dropped`, `notes inbox dropped`"), vec![])
}

/// The inbox page for the day [`collect_inbox`] read. It reads nothing itself.
fn render_inbox(day: &InboxDay, score: Option<&str>) -> status::Page {
    let mut rows: Vec<status::Row> = vec![dropped_row(day)];
    for ask in &day.asks {
        let from = inbox_name(&day.links, &ask.from);
        rows.push(row(
            true,
            ask.i,
            format!("{} asked you ({from}): {}", ask.at, ask.text),
            vec![("answer".into(), format!("agent-ask card {}", ask.id))],
        ));
    }
    rows.extend(outbox_rows(day));
    for (i, head) in day.captures.iter().enumerate() {
        rows.push(status::Row {
            attention: true,
            sort: (1, format!("{i:04}")),
            head: head.clone(),
            detail: vec![],
        });
    }
    let InboxDay {
        filed,
        joined,
        planned,
        added,
        moved,
        left,
        refused,
        ..
    } = *day;
    if filed + joined + planned + added + moved + left + refused > 0 {
        rows.push(status::Row {
            attention: false,
            sort: (2, String::new()),
            head: format!(
                "{filed} filed, {joined} joined, {planned} planned, {added} added by sessions, {moved} moved to a project inbox, {left} left, {refused} refused; each line and where it went: `notes log`"
            ),
            detail: vec![],
        });
    }
    let mut inboxes: Vec<String> = day
        .inboxes
        .iter()
        .map(|(n, count)| format!("{}: {count} waiting", inbox_name(&day.links, n)))
        .collect();
    inboxes.sort();
    inboxes.dedup();
    status::Page {
        feed: status::Feed::Inbox,
        stat: Some(format!(
            "{}: {filed} filed, {joined} joined, {planned} planned, {added} added by sessions, {left} left, {} asked you, {refused} refused, {}, {} captured{}",
            day.today,
            day.asks.len(),
            day.waiting_words(),
            day.captures.len(),
            score.map(|s| format!("; triage score {s}")).unwrap_or_default()
        )),
        rows,
        head: vec![status::Section {
            heading: "Reports".into(),
            guide: Some(
                "Filed for you to read. Older ones: `notes report list`, or agent-web Today -> Reports."
                    .into(),
            ),
            lines: day.reports.clone(),
        }],
        lead: vec![status::Section {
            heading: "Decisions for you".into(),
            guide: Some("Answer in the outbox: `<id>: <your answer>`".into()),
            lines: day.decisions.clone(),
        }],
        more: vec![
            ("Waiting in project inboxes".into(), inboxes),
            ("Your sheets, changed by sessions".into(), sheet_actions(&day.events)),
        ],
    }
}

/// Decisions listed by name; past this many the rest are counted per project.
// mechanism: how much of a list one page shows, the rest counted; no operator choice
const DECISIONS_SHOWN: usize = 10;

/// Every open `decide(...)` row of every project, either owner's, as page lines
/// `<id> <project>[ (agent)]: <words> (<priority>, <age>d)`: the highest priority first,
/// then the oldest. Past [`DECISIONS_SHOWN`] one line counts the rest per project. The rows are
/// read where `notes board` reads them; the page is the one place that lists them all.
fn decisions(dirs: &[(String, PathBuf)], name: &dyn Fn(&str) -> String) -> Vec<String> {
    use crate::agent_sheet::{owner, Lane};
    let today = Local::now().date_naive();
    // (priority rank, since, id, project, line)
    let mut found: Vec<(usize, NaiveDate, String, &str, String)> = Vec::new();
    for (n, d) in dirs {
        let Some(open) = crate::project_tasks::current_rows_for_dir(d) else {
            continue;
        };
        for l in open.rows.iter().map(|r| &r.text) {
            if md::row_type_area(l).is_none_or(|(t, _)| t != "decide") {
                continue;
            }
            let Some(id) = md::row_id(l) else { continue };
            let tag = md::task_priority(l).unwrap_or(md::default_priority());
            let rank = md::PRIORITIES
                .iter()
                .position(|(_, t, _)| *t == tag)
                .unwrap_or(md::DEFAULT_PRIORITY);
            let since = md::find_since(l, today).unwrap_or(today);
            let tags: Vec<String> = md::find_hashtags(l)
                .into_iter()
                .map(|t| format!("#{t}"))
                .collect();
            let text = md::task_text(l);
            let words: Vec<&str> = text
                .split_once("): ")
                .map_or(text.as_str(), |(_, r)| r)
                .split_whitespace()
                .filter(|w| !tags.contains(&w.to_lowercase()))
                .collect();
            let board = if owner(l) == Lane::Agent {
                " (agent)"
            } else {
                ""
            };
            let line = format!(
                "{id} {}{board}: {} ({}, {}d)",
                name(n),
                words.join(" "),
                md::PRIORITIES[rank].0,
                (today - since).num_days()
            );
            found.push((rank, since, id, n.as_str(), line));
        }
    }
    found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    found.dedup_by(|a, b| a.2 == b.2);
    let rest = found.split_off(found.len().min(DECISIONS_SHOWN));
    let mut lines: Vec<String> = found.into_iter().map(|f| f.4).collect();
    if !rest.is_empty() {
        let mut per: std::collections::BTreeMap<&str, usize> = Default::default();
        for f in &rest {
            *per.entry(f.3).or_default() += 1;
        }
        let mut per: Vec<(&str, usize)> = per.into_iter().collect();
        per.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let by: Vec<String> = per.iter().map(|(p, c)| format!("{p} {c}")).collect();
        lines.push(format!("... and {} more: {}", rest.len(), by.join(", ")));
    }
    lines
}

/// A session's or a runner's new row on a human sheet: intake that did not come through the
/// sweep, so the page counts it under Handled today. The human's own adds and the agent lane's
/// follow-ups are counted under "Your sheets, changed by sessions".
fn session_intake(e: &crate::ingest::Event) -> bool {
    e.action == "added" && e.lane == "human" && e.id.is_some() && e.by != "human"
}

/// Past this many, the page lists the newest and points at `notes log`.
// mechanism: how much of a list one page shows, the rest counted; no operator choice
const SHEET_ACTIONS_SHOWN: usize = 10;

/// The day's verb writes for the page: a line each for a row a session changed on the human's
/// own sheets, the newest [`SHEET_ACTIONS_SHOWN`], oldest first; every other write (the
/// human's own, Focus, the agent boards, dispatch's notes) is one count, `notes log` has each.
/// Intake has its own rows above, so a line added to the outbox, or added and then filed, or a
/// session's new row on a human sheet, is not told twice here.
fn sheet_actions(events: &[crate::ingest::Event]) -> Vec<String> {
    // A sweep wrote no sheet itself: its summary is on Log, a stopped one on the pipeline line.
    // An inbox line dropped is intake too.
    let told_above = |i: usize, e: &crate::ingest::Event| {
        agent_core::lines::INTAKE_STEPS.contains(&e.action.as_str())
            || e.action == "dropped"
            || session_intake(e)
            || (e.action == "added"
                && (e.from == "outbox"
                    || events[i + 1..].iter().any(|n| {
                        matches!(n.action.as_str(), "filed" | "dup")
                            && n.from == e.from
                            && n.text == e.text
                    })))
    };
    let (yours, rest): (Vec<_>, Vec<_>) = events
        .iter()
        .enumerate()
        .filter(|(i, e)| !told_above(*i, e))
        .map(|(_, e)| e)
        // A writer is a session or a runner unless it is the human or unrecorded.
        .partition(|e| {
            (e.lane == "human" || e.from == "focus") && !matches!(e.by.as_str(), "human" | "")
        });

    let hidden = yours.len().saturating_sub(SHEET_ACTIONS_SHOWN);
    let mut lines = Vec::new();
    if hidden > 0 {
        lines.push(format!("+{hidden} older, not shown: `notes log`"));
    }
    // `log_line` leads with `YYYY-MM-DD `; the page is one day, so its rows lead with the time.
    lines.extend(yours[hidden..].iter().map(|e| {
        let l = crate::ingest::log_line(e);
        l.get(11..).unwrap_or(&l).to_string()
    }));
    match rest.len() {
        0 => {}
        1 => lines.push("1 other write: `notes log`".into()),
        n => lines.push(format!("{n} other writes: `notes log`")),
    }
    lines
}

/// One event's row: under Needs you when `attention`, in the record's order.
fn row(attention: bool, i: usize, head: String, detail: Vec<(String, String)>) -> status::Row {
    status::Row {
        attention,
        sort: (if attention { 0 } else { 2 }, format!("{i:04}")),
        head,
        detail,
    }
}

/// Publish the inbox page and take any `## Inbox` section out of the note. The page is owned
/// by the machine that runs the intake sweep, the one holding the chain event log: that record
/// is per-machine state, so a second machine rendering the page from its own (empty) record
/// would fight the first through the vault's git sync.
pub(super) fn refresh_inbox(p: &Profile, log: &Logger, note: &Path) -> Result<()> {
    publish_and_strip(p, log, note, &inbox_page(p), inbox_present(p), "Inbox")
}

fn inbox_present(p: &Profile) -> bool {
    p.captures.is_dir() && crate::ingest::path(p).exists()
}

/// `notes ingest page`: publish the inbox page alone, which the sweep runs after each pass so
/// the summary is current without a full `notes today`.
pub fn publish_inbox_page(p: &Profile, log: &Logger) -> Result<i32> {
    status::publish(&p.root, &p.daily, log, &inbox_page(p), inbox_present(p))?;
    Ok(0)
}

/// Publish the inbox page with the kept triage score, for `notes report add` and `read`:
/// judge-eval takes seconds, and a mark-read click in agent-web waits on this.
pub fn publish_inbox_page_kept_score(p: &Profile, log: &Logger) -> Result<()> {
    let page = inbox_page_scored(p, false);
    status::publish(&p.root, &p.daily, log, &page, inbox_present(p))?;
    Ok(())
}

/// Core text of an inbox capture line, for display + dedup: strip a leading bullet or
/// checkbox (`-`, `- [ ]`, `- [x]`), a trailing `<!-- … -->` comment (the source's
/// session marker), and a trailing ` (sess …)` suffix (a re-rendered task). `None` when
/// nothing meaningful remains.
fn inbox_core(line: &str) -> Option<String> {
    let t = line.trim();
    let rest = t
        .strip_prefix("- [ ]")
        .or_else(|| t.strip_prefix("- [x]"))
        .or_else(|| t.strip_prefix("- [X]"))
        .or_else(|| t.strip_prefix('-'))?;
    let mut rest = rest.trim();
    if let Some(i) = rest.find("<!--") {
        rest = rest[..i].trim_end();
    }
    if rest.ends_with(')') {
        if let Some(p) = rest.rfind(" (sess ") {
            rest = rest[..p].trim_end();
        }
    }
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

#[cfg(test)]
mod tests;
