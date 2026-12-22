//! A day's record as markdown: Done by area and group, Doing, Next, Needs you, the sessions, who did
//! what, the spend, the flow and the timeline.

use super::{epoch, field_str};
use crate::json::{self, Value};

/// An open PR untouched longer than this is counted, not listed (the hub
/// Log tab keeps its own OPEN_DAYS = 7).
const OPEN_DAYS: i64 = 7; // mechanism: display only

/// `"\(.)"`: a string as itself, anything else as JSON.
fn s(v: &Value) -> String {
    v.text()
}

/// `\(a // "<alt>")`.
fn or(v: &Value, alt: &str) -> String {
    match v.truthy() {
        true => v.text(),
        false => alt.to_string(),
    }
}

/// The local `HH:MM` of a stamp: a UTC one is moved to this zone, another is read as written.
fn hm(v: &Value) -> String {
    let Some(t) = v.as_str() else {
        return match v.as_f64() {
            Some(t) => crate::clock::local_clock(t as i64),
            None => "-".into(),
        };
    };
    match epoch(t).filter(|_| t.ends_with('Z')) {
        Some(e) => crate::clock::local_clock(e as i64),
        None => t.chars().skip(11).take(5).collect(),
    }
}

fn clip(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        return text.to_string();
    }
    let head: String = text.chars().take(n - 3).collect();
    format!("{head}...")
}

fn cap(text: &str) -> String {
    let mut c = text.chars();
    match c.next() {
        Some(f) => format!("{}{}", f.to_ascii_uppercase(), c.as_str()),
        None => String::new(),
    }
}

/// A title with no `type(scope)!:` before it.
fn subject(title: &str) -> &str {
    let mut rest = title.trim_start_matches(|c: char| c.is_ascii_lowercase());
    if rest.len() == title.len() {
        return title;
    }
    if let Some((_, after)) = rest.strip_prefix('(').and_then(|r| r.split_once(')')) {
        rest = after;
    }
    let rest = rest.strip_prefix('!').unwrap_or(rest);
    match rest.strip_prefix(':') {
        Some(r) => r.trim_start_matches(' '),
        None => title,
    }
}

/// A list line of a title: the subject cut so the whole stays near 200, then `tail`.
fn item(title: &Value, tail: &str) -> String {
    let room = 198usize.saturating_sub(tail.chars().count()).max(60);
    format!("- {}{tail}", clip(&cap(subject(&s(title))), room))
}

fn money(v: &Value) -> String {
    match v.as_f64() {
        Some(x) => format!("${}", json::num((x * 100.0).round() / 100.0)),
        None => "-".into(),
    }
}

fn tok(v: &Value) -> String {
    match v.as_f64() {
        Some(x) if x >= 1e9 => format!("{}B", json::num((x / 1e8).floor() / 10.0)),
        Some(x) if x >= 1e6 => format!("{}M", json::num((x / 1e5).floor() / 10.0)),
        _ => s(v),
    }
}

/// A plan phase as one sentence: no bold, no `Phase N:` or `N.` before it, cut at its first stop.
fn step(phase: &str) -> String {
    let plain = phase.replace("**", "");
    let rest = unnumbered(&plain);
    let bytes = rest.as_bytes();
    let stop = (1..bytes.len())
        .find(|&i| bytes[i] == b'.' && matches!(bytes.get(i + 1), None | Some(b' ')));
    match stop {
        Some(i) => rest[..=i].to_string(),
        None => rest.to_string(),
    }
}

fn unnumbered(text: &str) -> &str {
    let digits = |t: &str| t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if let Some(after) = text.strip_prefix("Phase ") {
        let after = after.trim_start_matches(' ');
        let n = digits(after);
        if n > 0 {
            let mut rest = &after[n..];
            rest = rest
                .strip_prefix(|c: char| c.is_ascii_lowercase())
                .unwrap_or(rest);
            let paren = rest.trim_start_matches(' ').strip_prefix('(');
            if let Some((_, after)) = paren.and_then(|r| r.split_once(')')) {
                rest = after;
            }
            rest = rest.strip_prefix(':').unwrap_or(rest);
            return rest.trim_start_matches(' ');
        }
    }
    let n = digits(text);
    match text[n..].strip_prefix('.').filter(|_| n > 0) {
        Some(rest) => rest.trim_start_matches(' '),
        None => text,
    }
}

/// The blocks of the page, a line each.
struct Page(Vec<String>);

impl Page {
    fn line(&mut self, l: impl Into<String>) {
        self.0.push(l.into());
    }

    fn lines(&mut self, ls: &[&str]) {
        self.0.extend(ls.iter().map(|l| l.to_string()));
    }

    /// A heading and the blank line after it.
    fn head(&mut self, h: impl Into<String>) {
        self.line(h);
        self.line("");
    }
}

fn group(items: Vec<&Value>, key: impl Fn(&Value) -> Value) -> Vec<Vec<&Value>> {
    json::group_by(items, |v| key(v))
}

/// The largest group first, ties in the order they had.
fn by_size<T>(mut groups: Vec<Vec<T>>) -> Vec<Vec<T>> {
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    groups
}

/// The day's spend: the usage TOTAL row, the fleet cost total.
fn spend(record: &Value) -> Option<&Value> {
    record
        .at("usage")
        .items()
        .iter()
        .find(|r| field_str(r, "project") == "TOTAL")
}

fn done(p: &mut Page, record: &Value) {
    let merged: Vec<&Value> = record.at("merged").items().iter().collect();
    p.head("## Done");
    if merged.is_empty() {
        p.head("- Nothing merged.");
    }
    for area in group(merged, |m| m.at("area").clone()) {
        p.head(format!("### {} ({})", s(area[0].at("area")), area.len()));
        for members in by_size(group(area, |m| m.at("group").clone())) {
            p.head(format!(
                "#### {} ({})",
                s(members[0].at("group")),
                members.len()
            ));
            for pr in members {
                p.line(merged_line(pr));
            }
            p.line("");
        }
    }
}

fn merged_line(pr: &Value) -> String {
    let link = format!(
        " [{}#{}]({})",
        s(pr.at("repo")),
        s(pr.at("number")),
        s(pr.at("url"))
    );
    let by = pr.at("by");
    let who = match pr.at("author") {
        a if a.truthy() => format!(", {}", a.text()),
        _ if by.truthy() => String::new(),
        _ => ", no item".into(),
    };
    let at = hm(pr.at("merged_at"));
    let full = format!(" ({at}{who}, {}){link}", clip(&or(by, ""), 40));
    let tail = match by.truthy() && full.chars().count() <= 138 {
        true => full,
        false => format!(" ({at}{who}){link}"),
    };
    item(pr.at("title"), &tail)
}

fn recent(pr: &Value, now: i64) -> bool {
    epoch(field_str(pr, "updated_at")).is_some_and(|t| t >= (now - OPEN_DAYS * 86_400) as f64)
}

fn doing(p: &mut Page, open: &Value, now: i64) {
    p.head("## Doing");
    let all: Vec<&Value> = open.items().iter().collect();
    let total = all.len();
    let fresh: Vec<&Value> = all.into_iter().filter(|pr| recent(pr, now)).collect();
    let old = total - fresh.len();
    let area = |pr: &Value| pr.or("area", pr.at("repo")).clone();
    for members in group(fresh, area) {
        p.head(format!("### {}", s(&area(members[0]))));
        for pr in members {
            let draft = match pr.at("draft").truthy() {
                true => " (draft)",
                false => "",
            };
            let tail = format!(
                "{draft} [{}#{}]({})",
                s(pr.at("repo")),
                s(pr.at("number")),
                s(pr.at("url"))
            );
            p.line(item(pr.at("title"), &tail));
        }
        p.line("");
    }
    p.head(format!("{old} older open PRs not listed."));
}

fn next(p: &mut Page, next: &Value) {
    p.head("## Next");
    let rows: Vec<&Value> = next.items().iter().collect();
    if rows.is_empty() {
        p.head("- No session has a phase left.");
    }
    for members in group(rows, |r| r.at("area").clone()) {
        p.head(format!("### {}", s(members[0].at("area"))));
        for r in members {
            let total = r.at("total");
            let count = match total.truthy() {
                true => format!(", {} of {} done", or(r.at("done"), "0"), s(total)),
                false => String::new(),
            };
            let phase = clip(&cap(&step(&s(r.at("phase")))), 120);
            p.line(format!("- {phase} ({}{count})", s(r.at("who"))));
        }
        p.line("");
    }
}

fn needs_you(p: &mut Page, waiting: &Value) {
    p.head("## Needs you");
    let asks = waiting.at("asks").items();
    let q = or(waiting.at("questions"), &asks.len().to_string());
    let (main, needs) = (waiting.at("main").items(), waiting.at("needs").items());
    if main.is_empty() && needs.is_empty() && q == "0" {
        p.line("- Nothing.");
    }
    for m in main {
        let reason = field_str(m, "reason");
        let reason = match reason.split_once(" red: ") {
            Some((first, rest)) if !first.is_empty() && !first.contains(' ') => rest,
            _ => reason,
        };
        p.line(format!(
            "- Nightly red in {}: {}",
            s(m.at("repo")),
            clip(reason, 150)
        ));
    }
    blocked(p, needs);
    questions(p, &q, asks);
    p.line("");
}

/// One line a reason, the reason most sessions wait on first.
fn blocked(p: &mut Page, needs: &[Value]) {
    let why = |n: &Value| {
        let reason = n.at("reason");
        match reason.as_str().is_some_and(|r| r.contains("pending ask")) {
            true => Value::Str("asks".into()),
            false => reason.clone(),
        }
    };
    for members in by_size(group(needs.iter().collect(), why)) {
        let count = members.len();
        let n = match count {
            1 => "1 session".to_string(),
            c => format!("{c} sessions"),
        };
        let what = why(members[0]);
        let said = match what.as_str() {
            Some("asks") => format!("Questions hold up {n}"),
            _ => format!("{n} {} {}", if count == 1 { "is" } else { "are" }, s(&what)),
        };
        let who: Vec<String> = members.iter().take(4).map(|m| s(m.at("who"))).collect();
        let more = match count.checked_sub(4) {
            Some(k) if k > 0 => format!(", and {k} more"),
            _ => String::new(),
        };
        p.line(format!("- {said}: {}{more}.", who.join(", ")));
    }
}

fn questions(p: &mut Page, q: &str, asks: &[Value]) {
    if q != "0" {
        let said = match q {
            "?" => "Questions waiting on you could not be counted".to_string(),
            "1" => "1 question waits on you".into(),
            q => format!("{q} questions wait on you"),
        };
        p.line(format!("- {said}. List: fleet-bench asks."));
        for a in asks.iter().take(3) {
            let question = s(a.at("question")).replace('\n', " ");
            p.line(format!(
                "- Question: {} ({}, {})",
                clip(&question, 140),
                s(a.at("project")),
                hm(a.at("created"))
            ));
        }
    }
}

fn sessions(p: &mut Page, bench: &Value) {
    p.head("## Sessions");
    p.head(s(bench.at("headline")));
    p.lines(&[
        "| Session | Plan | Phase | Working h | Waiting on you h | PRs merged | CI reds | Cost |",
        "|---|---|---|---|---|---|---|---|",
    ]);
    for r in bench.at("sessions").items() {
        p.line(format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} |",
            s(r.at("target")),
            or(r.at("plan"), "-"),
            s(r.at("phase")),
            s(r.at("working_h")),
            s(r.at("waiting_h")),
            or(r.at("prs_merged"), "-"),
            or(r.at("ci_reds"), "-"),
            money(r.at("cost_usd"))
        ));
    }
    p.line("");
}

/// The By agent table: each cell is the day, the week to it in brackets. A row shows when either is
/// not zero.
fn agent_table(p: &mut Page, day: &Value, week: &Value) {
    let mut names: Vec<&str> = day
        .entries()
        .iter()
        .chain(week.entries())
        .map(|(k, _)| k.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    let sum = |v: &Value| v.entries().iter().map(|(_, n)| n.f()).sum::<f64>();
    names.retain(|n| sum(day.at(n)) + sum(week.at(n)) > 0.0);
    let merged = |of: &Value, n: &str| of.at(n).at("merged").f();
    names.sort_by(|a, b| {
        merged(day, b)
            .total_cmp(&merged(day, a))
            .then(merged(week, b).total_cmp(&merged(week, a)))
            .then(a.cmp(b))
    });
    p.head("## By agent");
    if names.is_empty() {
        p.line("- No PR merged and no trainee row moved.");
        return;
    }
    p.head("Each cell is the day, with the 7 days to it in brackets. Waiting review is what waits now.");
    p.lines(&[
        "| Agent | PRs merged | Waiting review | Sent back | Failed |",
        "|---|---|---|---|---|",
    ]);
    for n in names {
        let cell = |c: &str| {
            format!(
                "{} ({})",
                or(day.at(n).at(c), "0"),
                or(week.at(n).at(c), "0")
            )
        };
        p.line(format!(
            "| {n} | {} | {} | {} | {} |",
            cell("merged"),
            cell("waiting_review"),
            cell("sent_back"),
            cell("failed")
        ));
    }
}

fn trainee(p: &mut Page, rows: &[Value]) {
    p.head(format!("### Trainee rows ({})", rows.len()));
    for r in rows {
        let mut line = format!(
            "- {}: {} on {}",
            s(r.at("row")),
            s(r.at("outcome")).replace('_', " "),
            s(r.at("author"))
        );
        if r.at("reviewer").truthy() {
            line += &format!(", reviewed by {}", s(r.at("reviewer")));
        }
        if r.at("why").truthy() {
            line += &format!(" ({})", s(r.at("why")));
        }
        if r.at("pr").truthy() {
            let prs: Vec<String> = s(r.at("pr"))
                .split(' ')
                .map(|w| w.split_once('/').map_or(w, |(_, rest)| rest).to_string())
                .collect();
            line += &format!(" {}", prs.join(" "));
        }
        p.line(line);
    }
    p.line("");
}

fn spending(p: &mut Page, record: &Value) {
    p.head("## Spend by project");
    p.lines(&[
        "| Project | Sessions | Tokens | Cost |",
        "|---|---|---|---|",
    ]);
    let rows = record.at("usage").items();
    for r in rows {
        p.line(format!(
            "| {} | {} | {} | {} |",
            s(r.at("project")),
            s(r.at("sessions")),
            tok(r.at("tokens")),
            money(r.at("cost_usd"))
        ));
    }
    if rows.is_empty() {
        p.line("| - | - | - | the fleet cost was unreadable |");
    }
    p.line("");
    if let Some(u) = spend(record).filter(|u| u.at("burn_usd").truthy()) {
        p.head(format!(
            "- The fleet cost, about {}: {} API cash, {} subscription burn (agent-usage fleet-cost).",
            money(u.at("cost_usd")),
            money(u.at("cash_usd")),
            money(u.at("burn_usd"))
        ));
    }
}

/// The count of each bad and waiting verdict, else "all ok".
fn headline(passes: &[&Value]) -> String {
    let counts: Vec<String> = agent_core::verdicts::flagged()
        .filter_map(|w| {
            let n = passes
                .iter()
                .filter(|r| field_str(r, "verdict") == w)
                .count();
            (n > 0).then(|| format!("{n} {}", w.to_ascii_lowercase()))
        })
        .collect();
    match counts.is_empty() {
        true => "all ok".to_string(),
        false => counts.join(", "),
    }
}

/// The runner passes of the night, one row a runner in the order it first ran: its verdicts, the
/// worst first, then cost, EFFECT and score. The headline counts each bad and waiting verdict the
/// night had, and says all ok when it had none.
fn night(p: &mut Page, runners: &Value) {
    let passes: Vec<&Value> = runners.at("passes").items().iter().collect();
    let clock = |v: &Value| crate::clock::local_clock(v.f() as i64);
    let cost = |of: &[&Value]| {
        let priced: Vec<f64> = of
            .iter()
            .filter_map(|r| r.at("cost_usd").as_f64())
            .collect();
        (!priced.is_empty()).then(|| money(&Value::Num(priced.iter().sum())))
    };
    let flagged = headline(&passes);
    let priced = match cost(&passes) {
        Some(c) => format!(", {c} in calls"),
        None => ", no call priced".into(),
    };
    p.line(format!(
        "- Last night ({}-{}): {} passes, {flagged}{priced}",
        clock(runners.at("from")),
        clock(runners.at("to")),
        passes.len()
    ));
    let by_name = group(passes, |r| r.at("name").clone());
    for of in json::sort_by(by_name, |g| g[0].at("at").clone()) {
        let mut verdicts = group(of.clone(), |r| r.at("verdict").clone());
        verdicts.sort_by_key(|g| {
            let w = field_str(g[0], "verdict");
            let flagged = agent_core::verdicts::is_bad(w) || agent_core::verdicts::is_wait(w);
            (!flagged, std::cmp::Reverse(g.len()))
        });
        let said = match verdicts.as_slice() {
            [one] => s(one[0].at("verdict")),
            many => many
                .iter()
                .map(|g| format!("{} {}", g.len(), s(g[0].at("verdict"))))
                .collect::<Vec<_>>()
                .join(", "),
        };
        let first = of[0];
        let times = match of.len() {
            1 => String::new(),
            n => format!(" x{n}"),
        };
        p.line(format!(
            "  - {} {:<22} {said:<9} {:<6} {:<6} {}",
            clock(first.at("at")),
            format!("{}{times}", s(first.at("name"))),
            cost(&of).unwrap_or_else(|| "-".into()),
            or(first.at("effect"), "-"),
            s(first.at("score"))
        ));
    }
}

fn flow(p: &mut Page, record: &Value) {
    p.head("## Flow");
    let work = record.at("work");
    let q = work.at("queue");
    if q.truthy() {
        p.line(format!(
            "- Queue: {} queued, {} started, {} done ({} failed); lead p50 {} min, wait p50 {} min",
            or(q.at("queued"), "0"),
            or(q.at("started"), "0"),
            or(q.at("done"), "0"),
            or(q.at("failed"), "0"),
            or(q.dig(&["lead_minutes", "p50"]), "-"),
            or(q.dig(&["wait_minutes", "p50"]), "-")
        ));
    }
    board_line(p, work.at("board"));
    let phases = work.at("phases");
    if phases.truthy() {
        p.line(format!(
            "- Plan phases: {} ticked, {} added",
            s(phases.at("ticked")),
            s(phases.at("added"))
        ));
    }
    agent_lines(p, record.at("agents"));
    ci_lines(p, record);
    p.line("");
}

fn board_line(p: &mut Page, board: &Value) {
    if board != &Value::Null {
        let n = |k: &str| or(board.at(k), "-");
        // A record from before points were weighed (2026-11-24) has closed and no done.
        p.line(match board.get("done") {
            None => format!(
                "- Board: {} rows opened, {} closed, {} open",
                n("opened"),
                n("closed"),
                n("open_end")
            ),
            Some(_) => format!(
                "- Board: {} rows opened ({} pts), {} done ({} pts), {} dropped ({} pts), {} open ({} pts)",
                n("opened"),
                n("opened_pts"),
                n("done"),
                n("done_pts"),
                n("dropped"),
                n("dropped_pts"),
                n("open_end"),
                n("open_pts")
            ),
        });
    }
}

/// The sessions, the asks and last night's runner passes.
fn agent_lines(p: &mut Page, agents: &Value) {
    let o = agents.at("outcomes");
    if o.truthy() {
        p.line(format!(
            "- Sessions: {}, {} with no PR ({} of them edited files)",
            s(o.at("sessions")),
            s(o.at("no_pr")),
            s(o.at("no_pr_with_edits"))
        ));
    }
    let asks = agents.at("asks");
    if asks.truthy() {
        p.line(format!(
            "- Asks: {} open, oldest {} h",
            s(asks.at("open")),
            or(asks.at("age_h_max"), "-")
        ));
    }
    let runners = agents.at("runners");
    if runners != &Value::Null {
        match runners.at("passes").items().is_empty() {
            true => p.line("- Last night: no runner passes"),
            false => night(p, runners),
        }
    }
}

fn ci_lines(p: &mut Page, record: &Value) {
    for (repo, ci) in record.dig(&["ci", "repos"]).entries() {
        if !ci.at("runs").truthy() {
            continue;
        }
        let mut line = format!(
            "- CI {}: {} red of {} runs, {} on main",
            repo.rsplit('/').next().unwrap_or(repo),
            s(ci.at("red")),
            s(ci.at("runs")),
            or(ci.dig(&["main", "red"]), "0")
        );
        let cost = ci.at("cost");
        if cost.truthy() {
            line += &format!(
                ", gate wall p50 {} min, {} runner-hours, {} branches re-gated",
                or(cost.dig(&["gate", "wall", "p50"]), "-"),
                s(cost.dig(&["hours", "pool"])),
                s(cost.dig(&["regates", "branches_regated"]))
            );
        }
        p.line(line);
    }
}

/// The page's first sentence: what merged, the Done today cards and the spend.
fn summary(record: &Value) -> String {
    let merged = record.at("merged").items();
    let mut repos: Vec<String> = merged.iter().map(|m| s(m.at("repo"))).collect();
    repos.sort();
    repos.dedup();
    let cards = record.at("done");
    let cards = match cards.truthy() {
        true => format!(
            "{} shipped and {} checks (queue items, hub-core Done today); ",
            or(cards.at("shipped"), "?"),
            or(cards.at("checks"), "?")
        ),
        false => String::new(),
    };
    let spent = match spend(record) {
        None => "the fleet cost was unreadable".to_string(),
        Some(u) => {
            let about = match u.at("burn_usd") {
                Value::Null => "",
                _ => "about ",
            };
            format!(
                "{} sessions spent {about}{}",
                s(u.at("sessions")),
                money(u.at("cost_usd"))
            )
        }
    };
    let at: String = field_str(record, "gathered_at").chars().take(16).collect();
    format!(
        "{} PRs merged in {} repos; {cards}{spent}. Gathered {} by `day-log` (deterministic: the PR store, the fleet state document, fleet-bench, agent-usage).",
        merged.len(),
        repos.len(),
        at.replacen('T', " ", 1)
    )
}

/// The record's page, `week` being the by-agent tally of the 7 days to its date.
pub(super) fn markdown(record: &Value, week: &Value, now: i64) -> String {
    let mut p = Page(Vec::new());
    p.head(format!("# Day log, {}", s(record.at("date"))));

    p.head(summary(record));
    for key in ["tokens", "gates"] {
        if record.at(key).truthy() {
            p.head(s(record.at(key)));
        }
    }

    done(&mut p, record);
    if record.at("open").truthy() {
        doing(&mut p, record.at("open"), now);
    }
    if record.at("next").truthy() {
        next(&mut p, record.at("next"));
    }
    if record.at("waiting").truthy() {
        needs_you(&mut p, record.at("waiting"));
    }
    if record.at("bench").truthy() {
        sessions(&mut p, record.at("bench"));
    }
    let by_agent = record.dig(&["work", "by_agent"]);
    if by_agent.truthy() {
        agent_table(&mut p, by_agent, week);
        p.line("");
    }
    if !record.at("trainee").items().is_empty() {
        trainee(&mut p, record.at("trainee").items());
    }
    spending(&mut p, record);
    if record.at("work").truthy() {
        flow(&mut p, record);
    }
    let timeline = record.at("timeline").items();
    if !timeline.is_empty() {
        p.head("## Timeline");
        for line in timeline {
            let text: String = s(line).chars().skip(11).collect();
            p.line(format!("- {text}"));
        }
    }
    p.0.join("\n") + "\n"
}
