//! What the briefing says shipped and what moved: landed changes, projects, builds, the overnight runs and the money lines.

use super::*;
use crate::reading::NOT_READ;

/// A task title without its trailing "(id)" or "(#123)": the id goes last, and in the overview
/// not at all. Only an id-shaped token goes; "(again)" or "(beta)" is the title's own.
pub(super) fn plain_title(t: &str) -> &str {
    let t = t.trim();
    let id_shaped = |w: &str| {
        let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
        w.strip_prefix('#').is_some_and(digits)
            || w.rsplit_once('-').is_some_and(|(head, n)| {
                !head.is_empty()
                    && head
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    && digits(n)
            })
    };
    match t.rfind(" (") {
        Some(at) if t.ends_with(')') && id_shaped(&t[at + 2..t.len() - 1]) => &t[..at],
        _ => t,
    }
}

pub(super) fn is_fix(title: &str) -> bool {
    ["fix(", "fix:", "fix!"]
        .iter()
        .any(|p| title.starts_with(p))
}

/// One merged PR of yesterday, with how it ranks: 0 urgent, 1 high, 2 a fix, 3 the rest. `fix`
/// is separate from the rank, so an urgent fix still counts as one.
pub(super) struct Change<'a> {
    title: &'a str,
    area: &'a str,
    project: &'a str,
    rank: u8,
    fix: bool,
}

/// Yesterday's merged PRs, each ranked by the queue item that carried it (the day log's `by` is
/// that item's slug or its board row id). The queue owns priority and type; nothing is copied.
pub(super) fn changes<'a>(i: &'a Inputs, rec: &'a Value) -> Vec<Change<'a>> {
    let items: Vec<&Item> = i.landed_items.iter().flatten().collect();
    let carrier = |id: &str| {
        items.iter().copied().find(|it| {
            it.slug == id || it.row_id.as_deref().and_then(|r| r.rsplit(':').next()) == Some(id)
        })
    };
    rec["merged"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let title = r["title"].as_str().unwrap_or_default();
            let item = r["by"].as_str().and_then(carrier);
            let fix = is_fix(title) || item.is_some_and(|it| it.kind.as_deref() == Some("fix"));
            let rank = match item.map(|it| it.priority.as_str()) {
                Some("urgent") => 0,
                Some("high") => 1,
                _ if fix => 2,
                _ => 3,
            };
            Change {
                title: plain_title(title),
                area: r["area"].as_str().unwrap_or_default(),
                project: r["project"].as_str().unwrap_or_default(),
                rank,
                fix,
            }
        })
        .collect()
}

/// Landed yesterday: the product changes, urgent and high first, then fixes, then the rest in
/// merge order; the fleet's own tooling is one count line. The second value is the headline's
/// "Yesterday N PRs, U urgent, F fixes" when yesterday's record was read.
pub(super) fn landed(i: &Inputs) -> (Vec<String>, Option<String>) {
    let Some((rec, _)) = yesterday_and_avg(i, merged) else {
        return (
            vec![Reading::NotRead("no day-log record for yesterday.".into()).sentence("")],
            None,
        );
    };
    let all = changes(i, rec);
    let summary = format!(
        "Yesterday {}, {} urgent, {}.",
        plural(all.len(), "PR", "PRs"),
        all.iter().filter(|c| c.rank == 0).count(),
        plural(all.iter().filter(|c| c.fix).count(), "fix", "fixes")
    );
    let (fleet, mut product): (Vec<&Change>, Vec<&Change>) =
        all.iter().partition(|c| c.area == FLEET_AREA);
    product.sort_by_key(|c| c.rank);
    let mut lines: Vec<String> = product
        .iter()
        .take(LANDED_SHOWN)
        .map(|c| {
            // The title leads and the area (and "urgent") go last: an id-shaped word up front
            // reads as a machine name (comms-standard).
            let tags: Vec<&str> = [
                (!c.area.is_empty()).then_some(c.area),
                (c.rank == 0).then_some("urgent"),
            ]
            .into_iter()
            .flatten()
            .collect();
            let tags = if tags.is_empty() {
                String::new()
            } else {
                format!(" ({})", tags.join(", "))
            };
            cap(&format!("{}{tags}", c.title), ITEM_MAX)
        })
        .collect();
    if product.is_empty() {
        lines.push("No product changes landed.".into());
    } else if product.len() > LANDED_SHOWN {
        lines.push(format!(
            "and {} more product changes: see the shipped list.",
            product.len() - LANDED_SHOWN
        ));
    }
    if !fleet.is_empty() {
        lines.push(format!(
            "Fleet tooling: {}, {} urgent (see the agents briefing).",
            plural(fleet.len(), "change", "changes"),
            fleet.iter().filter(|c| c.rank == 0).count()
        ));
    }
    (lines, Some(summary))
}

/// One product nightly workflow of a day-log record's CI block that ran.
pub(super) struct Nightly<'a> {
    repo: &'a str,
    wf: &'a str,
    green: u64,
    runs: u64,
}

/// The record's nightly workflows that ran, the fleet's own repo (`.dotfiles*`) left out: Builds
/// and Projects both read them from here.
pub(super) fn nightlies(rec: &Value) -> Vec<Nightly<'_>> {
    let mut out = vec![];
    for (repo, v) in rec["ci"]["repos"].as_object().into_iter().flatten() {
        let name = repo.rsplit('/').next().unwrap_or(repo);
        if name.starts_with(".dotfiles") {
            continue;
        }
        for (wf, n) in v["cost"]["nightly"].as_object().into_iter().flatten() {
            let runs = n["runs"].as_u64().unwrap_or(0);
            if runs > 0 {
                out.push(Nightly {
                    repo: name,
                    wf,
                    green: n["green"].as_u64().unwrap_or(0),
                    runs,
                });
            }
        }
    }
    out
}

/// What one project did in the window: the numbers its Projects line says.
#[derive(Default)]
pub(super) struct Moved<'a> {
    merged: usize,
    fixes: usize,
    red: Vec<&'a str>,
    deploys: Vec<String>,
}

/// Projects: one line per project that merged product changes yesterday, has a red nightly, or
/// deployed in the window, red first, then by merges; the fleet's own tooling is the agents
/// briefing's. Each line ends with the project's drill-down when it has one. Built from the
/// data Landed, Builds and Overnight already read; nothing is stored.
pub(super) fn projects(i: &Inputs) -> Vec<String> {
    let Some((rec, _)) = yesterday_and_avg(i, merged) else {
        return vec![Reading::NotRead("no day-log record for yesterday.".into()).sentence("")];
    };
    let mut rows: Vec<(&str, Moved)> = moved(i, rec).into_iter().collect();
    rows.sort_by_key(|(name, m)| (m.red.is_empty(), std::cmp::Reverse(m.merged), *name));
    let mut lines: Vec<String> = rows
        .iter()
        .take(PROJECTS_SHOWN)
        .map(|(name, m)| project_line(i, name, m))
        .collect();
    if rows.len() > PROJECTS_SHOWN {
        lines.push(format!(
            "and {} more projects: see the shipped list.",
            rows.len() - PROJECTS_SHOWN
        ));
    }
    if lines.is_empty() {
        lines.push("No project merged, went red or shipped.".into());
    }
    lines
}

/// What each project did: its product merges in `rec`, its red nightlies and its deploys in the
/// window, the fleet's own projects left out.
fn moved<'a>(i: &'a Inputs, rec: &'a Value) -> BTreeMap<&'a str, Moved<'a>> {
    let mut by: BTreeMap<&str, Moved> = BTreeMap::new();
    for c in changes(i, rec).iter().filter(|c| c.area != FLEET_AREA) {
        let m = by
            .entry(if c.project.is_empty() {
                "no project"
            } else {
                c.project
            })
            .or_default();
        m.merged += 1;
        m.fixes += usize::from(c.fix);
    }
    for n in nightlies(rec).iter().filter(|n| n.green < n.runs) {
        by.entry(project_of(&i.days, n.repo))
            .or_default()
            .red
            .push(n.wf);
    }
    for r in i.releases.iter().flatten() {
        if FLEET_PROJECTS.contains(&r.project.as_str()) {
            continue;
        }
        if let Some(d) = r.deploys.last.as_ref().filter(|d| d.at >= i.since) {
            let what = match d.state.as_str() {
                "ok" => "deployed",
                "fail" => "failed to deploy",
                other => other,
            };
            by.entry(r.project.as_str())
                .or_default()
                .deploys
                .push(format!("{} {} {what}", d.version, r.channel));
        }
    }
    by
}

/// The CI block keys a repo, the merge record names its project: join them through the merges.
/// Any merge in the kept days names the repo's project, so a quiet day still joins; a repo that
/// never merged in them keeps its own name (and no link).
fn project_of<'a>(days: &'a [(String, Value)], repo: &'a str) -> &'a str {
    days.iter()
        .rev()
        .flat_map(|(_, d)| d["merged"].as_array().into_iter().flatten())
        .find(|r| {
            r["repo"]
                .as_str()
                .map(|n| n.rsplit('/').next().unwrap_or(n))
                == Some(repo)
                && r["project"].as_str().is_some_and(|p| !p.is_empty())
        })
        .and_then(|r| r["project"].as_str())
        .unwrap_or(repo)
}

/// One project's line: merges and fixes, red nightlies, deploys, capped, then its drill-down.
fn project_line(i: &Inputs, name: &str, m: &Moved) -> String {
    let mut parts = vec![];
    if m.merged > 0 {
        parts.push(match m.fixes {
            0 => format!("{} merged", m.merged),
            f => format!("{} merged ({})", m.merged, plural(f, "fix", "fixes")),
        });
    }
    if !m.red.is_empty() {
        let wfs: Vec<String> = m.red.iter().map(|w| w.to_string()).collect();
        parts.push(format!("nightly {} red", names(&wfs, 3)));
    }
    parts.extend(m.deploys.iter().cloned());
    let link = i.drill.get(name).map_or(String::new(), |l| format!(" {l}"));
    let room = ITEM_MAX.saturating_sub(link.chars().count());
    format!(
        "{}{link}",
        cap(&format!("{name}: {}.", parts.join(", ")), room)
    )
}

/// Builds and releases: channels whose newest deployment is in the window, channels whose live
/// version is not what is pinned, and yesterday's product nightlies by name.
pub(super) fn builds(i: &Inputs) -> Vec<String> {
    let mut out = vec![];
    match &i.releases {
        None => out.push(Reading::NotRead("release-state could not be read.".into()).sentence("")),
        Some(rows) => {
            for r in rows {
                if let Some(d) = r.deploys.last.as_ref().filter(|d| d.at >= i.since) {
                    let what = match d.state.as_str() {
                        "ok" => "deployed",
                        "fail" => "failed to deploy",
                        other => other,
                    };
                    out.push(cap(
                        &format!(
                            "{} {}: {} {what} at {}.",
                            r.project,
                            r.channel,
                            d.version,
                            clock(d.at)
                        ),
                        ITEM_MAX,
                    ));
                }
                if r.status == "drift" {
                    out.push(cap(
                        &format!(
                            "{} {}: live is {} but {} is pinned.",
                            r.project,
                            r.channel,
                            r.live.version.as_deref().unwrap_or(NOT_READ),
                            r.pinned.version.as_deref().unwrap_or("nothing")
                        ),
                        ITEM_MAX,
                    ));
                }
            }
        }
    }
    let mut green = vec![];
    let mut reds = vec![];
    if let Some((rec, _)) = yesterday_and_avg(i, merged) {
        for n in nightlies(rec) {
            if n.green < n.runs {
                reds.push(format!(
                    "{} nightly {} is red ({} of {} green).",
                    n.repo, n.wf, n.green, n.runs
                ));
            } else {
                green.push(format!("{} {}", n.repo, n.wf));
            }
        }
    }
    out.extend(reds);
    // The section's cap leaves room for the green line, so a busy day folds instead of failing lint.
    if out.len() > BUILDS_SHOWN {
        let more = out.len() - BUILDS_SHOWN;
        out.truncate(BUILDS_SHOWN);
        out.push(format!(
            "and {more} more build changes: see the agents briefing."
        ));
    }
    if !green.is_empty() {
        out.push(cap(
            &format!("Nightlies green: {}.", names(&green, 4)),
            ITEM_MAX,
        ));
    }
    if out.is_empty() {
        out.push(format!("No release changes since {}.", clock(i.since)));
    }
    out
}

/// How much of a cancel's reason the briefing line quotes.
pub(super) const CANCEL_WHY_MAX: usize = 30; // limit(size): the quote in one line; a longer one is cut

/// One line when anything finished as cancelled in the window, whatever its project (a mass
/// cancel is the thing to see): how many, how many of them are work the human asked for (`from: human`; the work, not the cancel), and who
/// cancelled the most with their first reason. The Queue tab's cancelled chip lists them.
pub(super) fn cancelled_line(i: &Inputs) -> Option<String> {
    let all: Vec<&Item> = i
        .done
        .iter()
        .flatten()
        .filter(|it| it.cancelled())
        .collect();
    if all.is_empty() {
        return None;
    }
    let mut by: BTreeMap<&str, Vec<&Item>> = BTreeMap::new();
    for it in &all {
        by.entry(it.canceller()).or_default().push(it);
    }
    // The most cancels first; a tie keeps the sorted name.
    let (who, theirs) = by
        .iter()
        .max_by_key(|(w, v)| (v.len(), std::cmp::Reverse(**w)))?;
    // The top canceller's first reason, else any cancel's, so a reason given by another canceller is not hidden.
    let why = theirs
        .iter()
        .chain(all.iter())
        .find_map(|it| it.recorded_reason())
        .map_or_else(
            || "no reason recorded".to_string(),
            |w| cap(w, CANCEL_WHY_MAX),
        );
    let mine = all.iter().filter(|it| it.source() == Some("human")).count();
    let more = match by.len() - 1 {
        0 => String::new(),
        n => format!(", and {}", plural(n, "other canceller", "other cancellers")),
    };
    Some(cap(
        &format!(
            "{} cancelled, {mine} you asked for: by {who}, {why}{more}. See Queue, cancelled.",
            all.len()
        ),
        ITEM_MAX,
    ))
}

/// Overnight: product work that failed, and product watches still red. The fleet's own failures
/// are the agent briefing's; a critical mail is a sheet row, so Needs you has it.
pub(super) fn overnight(i: &Inputs) -> Vec<String> {
    // Each kind shows its first `OVERNIGHT_EACH`, then one line for the rest, so a night of
    // eleven failed items does not push the red watches off the page.
    fn capped(mut lines: Vec<String>, what: &str, out: &mut Vec<String>) {
        let more = lines.len().saturating_sub(OVERNIGHT_EACH);
        lines.truncate(OVERNIGHT_EACH);
        out.extend(lines);
        if more > 0 {
            out.push(format!("and {more} more {what}."));
        }
    }
    let mut out = vec![];
    // A source that could not be read is said so, never folded into "Nothing broke overnight".
    let mut unread = vec![];
    if i.done.is_none() {
        unread.push(Reading::NotRead("finished work could not be read.".into()).sentence(""));
    }
    if i.releases.is_none() {
        unread.push(Reading::NotRead("release-state could not be read.".into()).sentence(""));
    }
    let failed = i
        .done
        .iter()
        .flatten()
        .filter(|it| {
            it.status.as_deref() == Some("failed") && !FLEET_PROJECTS.contains(&it.project.as_str())
        })
        .map(|it| {
            cap(
                &format!("{}: {} failed.", it.project, it.title.full()),
                ITEM_MAX,
            )
        })
        .collect();
    capped(failed, "failed work items", &mut out);
    out.extend(cancelled_line(i));
    let watches = i
        .releases
        .iter()
        .flatten()
        .flat_map(|r| {
            r.telemetry
                .iter()
                .filter(|w| matches!(w.state.as_str(), "TRIP" | "ERROR"))
                .map(move |w| (r, w))
        })
        .map(|(r, w)| {
            let what = if w.state == "ERROR" {
                "cannot be checked"
            } else {
                "is tripped"
            };
            let since = w
                .since
                .map_or_else(String::new, |s| format!(" for {}", age(i.now - s)));
            cap(
                &format!("{}: watch {} {what}{since}.", r.project, w.watch),
                ITEM_MAX,
            )
        })
        .collect();
    capped(watches, "product watches still red", &mut out);
    out.extend(unread);
    if out.is_empty() {
        out.push("Nothing broke overnight.".into());
    }
    out
}

/// Money: what yesterday cost, then one line per store and trader account of what it made. A
/// source that could not be read says so, never $0.
pub(super) fn money_lines(i: &Inputs) -> Vec<String> {
    let mut out = vec![];
    match yesterday_and_avg(i, spent) {
        Some((rec, avg)) if spent(rec).is_some() => {
            let mut s = format!("Spent yesterday {}", usd(spent(rec).unwrap_or(0.0)));
            if let Some(a) = avg {
                s += &format!(" ({AVG_DAYS}-day avg {})", usd(a));
            }
            out.push(s + ".");
        }
        _ => out.push("Spend not read: no day-log record for yesterday.".into()),
    }
    match &i.sales {
        Some(sources) => out.extend(
            sources
                .iter()
                .map(|s| cap(&crate::money::line(s), ITEM_MAX)),
        ),
        None => out.push("Stores: not read, store-sales could not run.".into()),
    }
    match &i.trader {
        Some(sources) => out.extend(
            sources
                .iter()
                .map(|s| cap(&crate::money::line(s), ITEM_MAX)),
        ),
        None => out.push("Trader: not read, its reader did not run.".into()),
    }
    out
}
