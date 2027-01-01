//! The Alerts page described once (`view`): Health, Firing with its opened row, Fixes, Watches and
//! History as the lines, tables and controls both hubs draw, in `layout.rs`'s order. A word, a
//! figure or a column of Alerts is written here; hub-tui's `pagedraw.rs` and agent-web's
//! `page.js` only draw it, and agent-web's `alerts.js` wires the controls a `Ctl` marks.

use std::collections::HashMap;

use super::{Alert, Alerts, Pending, ALERTMANAGER, HOLD};
use crate::actions::Action;
use crate::display::Shown;
use crate::fleet::runner::Watch;
use crate::home::Level;
use crate::links::{Kind as LinkKind, Link};
use crate::reds::Red;
use crate::table::{self, Keys, View};
use crate::view::{
    clock, Cell, Col, Ctl, Fold, Go, Head, How, Kind, Part, Row, Run, Section, Table, Tile, Tone,
    WatchHold,
};

/// The view keys' prefix of each table past Firing's (the plain keys, so old links stay valid).
pub const FIXES: &str = "f";
pub const WATCHES: &str = "w";
pub const HISTORY: &str = "h";
pub const PENDING: &str = "p";
/// The view key that names the opened firing row (`key`).
pub const OPEN: &str = "sel";
/// The least room a table's name gets on a narrow terminal: other columns drop until it has this.
/// Of the names live on 2026-12-29 it holds 28 of Firing's 34 whole and all of Fixes'.
const NAME: usize = 44; // mechanism: the page's shape on every terminal, not a per-host choice

/// How the page is viewed: each table's view and page (no Fixes page: every fix, the terminal), the firing row opened (its `key`), the
/// spool `agent-notify pending` listed (None where it is not read: the terminal), and now.
#[derive(Debug, Default, Clone)]
pub struct Opts<'a> {
    pub firing: View,
    pub fixes: View,
    pub fixes_page: Option<usize>,
    pub watches: View,
    pub history: View,
    pub pending_view: View,
    pub pending_page: usize,
    pub sel: Option<String>,
    pub pending: Option<Result<&'a [Pending], &'a str>>,
    pub now: i64,
}

impl<'a> Opts<'a> {
    /// The page as the web's view keys ask for it.
    pub fn of(
        q: &HashMap<String, String>,
        pending: Result<&'a [Pending], &'a str>,
        now: i64,
    ) -> Self {
        let (f, p) = (Keys::of(q, FIXES), Keys::of(q, PENDING));
        Opts {
            firing: Keys::of(q, "").view::<Alert>(),
            fixes: f.view::<&Red>(),
            fixes_page: Some(f.page()),
            watches: Keys::of(q, WATCHES).view::<Watch>(),
            history: Keys::of(q, HISTORY).view::<Action>(),
            pending_view: p.view::<Pending>(),
            pending_page: p.page(),
            sel: q.get(OPEN).filter(|s| !s.is_empty()).cloned(),
            pending: Some(pending),
            now,
        }
    }
}

/// The ASCII unit separator: no rule name, watch or place holds it, so no row's parts name another's.
const KEY_SEP: char = '\u{1f}';

/// A firing row's key: its source, what and place, `KEY_SEP` apart. One Alertmanager rule fires
/// once per place, under one summary, so all three name it.
pub fn key(a: &Alert) -> String {
    format!(
        "{}{KEY_SEP}{}{KEY_SEP}{}",
        a.source,
        a.what.full(),
        a.location
    )
}

/// The named sections of Alerts in the given order, so a hub showing one inner tab builds only its
/// sections.
pub fn page_of(a: &Alerts, o: &Opts, ids: &[&'static str]) -> Vec<Section> {
    ids.iter()
        .filter_map(|id| {
            let (head, parts) = match *id {
                "health" => health(a, o),
                "firing" => firing(a, o),
                "fixes" => fixes(a, o),
                "watches" => watches(a, o),
                "history" => history(a, o),
                _ => return None,
            };
            Some(Section { id, head, parts })
        })
        .collect()
}

type Built = (Option<Head>, Vec<Part>);

/// A section's head, folded on the web under its section id `key`.
fn head(key: &'static str, count: Option<usize>, tone: Tone, says: &str) -> Option<Head> {
    let mut name = key.to_string();
    name[..1].make_ascii_uppercase();
    Some(Head {
        name: Shown::title(&name),
        count: count.map(|n| n.to_string()),
        tone,
        says: (!says.is_empty()).then(|| Shown::note_kept(says)),
        fold: Some(Fold::web(key)),
    })
}

fn tone(l: Level) -> Tone {
    Tone::level(l.into())
}

fn dim(s: &str) -> Cell {
    Cell::tone(if s.is_empty() { "-" } else { s }, Tone::Dim)
}

fn ago(t: Option<i64>, now: i64) -> String {
    t.map_or("-".into(), |t| agent_core::fmt::age(now - t))
}

fn when(t: Option<i64>, now: i64) -> String {
    t.map_or("-".into(), |t| clock(t, now))
}

/// The page that shows why a health domain is in its state. Any other domain has none: its watches
/// are Firing's rows, right under its tile.
fn explains(domain: &str) -> Option<String> {
    let tab = match domain {
        "agents" => "sessions",
        "ci" => "ci",
        "queue" => "flow",
        "spend" => "costs",
        "k3s" | "machines" => "infra",
        _ => return None,
    };
    Some(Link::tab(tab).href())
}

/// Health: a state tile per pulse line (ntfy where the spool is read, agents, ci), one per other
/// chip that is not green, worst first, and one that counts and names the green rest; then when
/// it was read.
fn health(a: &Alerts, o: &Opts) -> Built {
    let pulse = super::pulse(a, o.pending.unwrap_or(Ok(&[])), o.now);
    let pulse: Vec<_> = pulse
        .into_iter()
        .filter(|l| o.pending.is_some() || l.name != "ntfy")
        .collect();
    let bad =
        |t: Level| a.health.iter().any(|c| c.level == t) || pulse.iter().any(|l| l.level == t);
    let worst = if bad(Level::Red) {
        Tone::Bad
    } else if a.health.iter().any(|c| c.level != Level::Ok)
        || pulse.iter().any(|l| l.level == Level::Warn)
    {
        Tone::Warn
    } else {
        Tone::Plain
    };
    let mut tiles: Vec<Tile> = pulse
        .iter()
        .map(|l| Tile::state(l.name, l.level, l.why.full(), explains(l.name)))
        .collect();
    let mut rest: Vec<_> = a
        .health
        .iter()
        .filter(|c| !pulse.iter().any(|l| l.name == c.domain))
        .collect();
    rest.sort_by_key(|c| match c.level {
        Level::Red => 0,
        Level::Warn => 1,
        Level::Nodata => 2,
        Level::Ok => 3,
    });
    let (green, off): (Vec<_>, Vec<_>) = rest.into_iter().partition(|c| c.level == Level::Ok);
    tiles.extend(
        off.iter()
            .map(|c| Tile::state(&c.domain, c.level, "", explains(&c.domain))),
    );
    if !green.is_empty() {
        let names: Vec<&str> = green.iter().map(|c| c.domain.as_str()).collect();
        tiles.push(Tile {
            label: Shown::name("others ok"),
            value: Shown::name(&green.len().to_string()),
            tone: Tone::Ok,
            sub: vec![Run::new(&names.join(", "), Tone::Dim)],
            ..Tile::default()
        });
    }
    let mut parts = vec![Part::Tiles { tiles }];
    if a.health.is_empty() {
        parts.push(Part::line(
            "No health: Prometheus did not answer.",
            Tone::Plain,
        ));
    }
    let read = format!("Read {}", clock(a.at, o.now));
    parts.push(Part::line(&read, Tone::Plain));
    let n = (!a.health.is_empty()).then_some(a.health.len());
    (head("health", n, worst, ""), parts)
}

/// Firing: its counts, the table, then the opened row's words and controls.
fn firing(a: &Alerts, o: &Opts) -> Built {
    let c = &a.counts;
    let alerts = match c.alertmanager_alerts {
        n if n == c.alertmanager => String::new(),
        n => format!(" ({n} alerts)"),
    };
    let says = format!(
        "{} trip, {} error, {} no owner, {} {ALERTMANAGER}{alerts}",
        c.tripped, c.errors, c.no_owner, c.alertmanager
    );
    let (rows, summary) = o.firing.summary(&a.firing);
    let open = o.sel.as_deref();
    let rows = rows
        .iter()
        .map(|r| {
            let k = key(r);
            let kind = if open == Some(k.as_str()) {
                Kind::Sel
            } else {
                Kind::Plain
            };
            Row {
                go: Some(Go {
                    key: OPEN,
                    pick: k,
                    how: How::Flip,
                }),
                ..Row::of(firing_cells(r, o.now)).kind(kind)
            }
        })
        .collect();
    let empty = if a.firing.is_empty() {
        "Nothing is firing."
    } else {
        "No firing row matches."
    };
    let mut parts = vec![Part::table(Table {
        pre: "",
        id: "al",
        hint: "search, or project:dotfiles system:fleet source:sentinel state:no owner",
        view: Some(summary),
        cols: vec![
            Col::new("sev", "sev", false, 0),
            Col::new("what", "what", false, 0).flex(NAME),
            Col::new("project", "project", false, 6).capped(16),
            Col::new("system", "system", false, 8).capped(16),
            Col::new("source", "source", false, 7),
            Col::new("since", "since", true, 5),
            Col::new("owner", "owner", false, 3).capped(22),
            Col::new("state", "state", false, 2),
        ],
        rows,
        empty: Some(Shown::note_kept(empty)),
        ..Table::default()
    })];
    if let Some(r) = open.and_then(|k| a.firing.iter().find(|r| key(r) == k)) {
        parts.extend(opened(r, o.now));
    }
    parts.push(Part::Keys {
        keys: "/ searches, f steps the state, s sorts, S flips, x clears, Enter opens a row, o its fix PR, i its queue item",
    });
    (head("firing", Some(c.firing), tone(a.level), &says), parts)
}

fn firing_cells(r: &Alert, now: i64) -> Vec<Cell> {
    let what = match r.pages.as_slice() {
        [one] if one.what != r.what => format!("{}: {}", r.what.full(), one.what.full()),
        [] | [_] => r.what.full().to_string(),
        many => format!("{} ({} alerts)", r.what.full(), many.len()),
    };
    vec![
        Cell::tone(&r.sev, Tone::level(r.sev_level)),
        Cell::new(&what),
        dim(&r.project),
        dim(&r.system),
        dim(&r.source),
        Cell::new(&ago(r.since, now)),
        Cell {
            href: (!r.owner_href.is_empty()).then(|| r.owner_href.clone()),
            ..Cell::new(&r.owner)
        },
        Cell::tone(&r.state, Tone::level(r.state_level)),
    ]
}

/// A label and its words, or nothing when it has none.
fn said(label: &str, text: &str) -> Option<Part> {
    (!text.is_empty()).then(|| Part::line(&format!("{label}: {text}"), Tone::Plain))
}

/// `OWNER/REPO#N` from a fix PR's page (GitHub's /pull/N, Forgejo's /pulls/N), which Resolve is
/// filled with.
fn pr_ref(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let parts: Vec<&str> = path.split('/').collect();
    parts.windows(4).find_map(|w| match w {
        [owner, repo, "pull" | "pulls", n]
            if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) =>
        {
            Some(format!("{owner}/{repo}#{n}"))
        }
        _ => None,
    })
}

/// The opened firing row: what it checks, where, what to do, its fix and its controls, then its
/// last probe output; an Alertmanager rule's opens its alerts instead.
fn opened(r: &Alert, now: i64) -> Vec<Part> {
    let mut out = vec![Part::line(r.what.full(), Tone::Plain)];
    out.extend(said("What it checks", r.about.full()));
    if !r.pages.is_empty() {
        out.extend(said("What to do", r.action.full()));
        out.push(Part::table(pages(r, now)));
        return out;
    }
    out.extend(said("Where", &r.location));
    out.extend(said("What to do", r.action.full()));
    if !r.owner_href.is_empty() {
        out.push(Part::Line {
            runs: vec![
                Run::new("Its fix", Tone::Dim),
                Run::link(&r.owner, r.owner_href.clone()),
            ],
        });
    }
    if let Some(u) = &r.pr_url {
        out.push(Part::Line {
            runs: vec![Run::new("Fix PR", Tone::Dim), Run::link(u, u.clone())],
        });
    }
    if r.source == HOLD {
        let what = r.what.full();
        out.push(Part::Ctl(Ctl::new(
            "hold-release",
            what.strip_prefix("hold ").unwrap_or(what),
        )));
    }
    if r.source == "sentinel" {
        out.push(Part::Ctl(Ctl {
            pr: r.pr_url.as_deref().and_then(pr_ref),
            ..Ctl::new("watch", r.what.full())
        }));
    }
    out.extend(Part::lines(r.probe_output.lines(), Tone::Plain));
    if r.about.is_empty()
        && r.location.is_empty()
        && r.action.is_empty()
        && r.probe_output.is_empty()
    {
        out.push(Part::line(
            &format!(
                "No watch file says more: {} reports only that it is red.",
                r.source
            ),
            Tone::Plain,
        ));
    }
    out
}

/// An Alertmanager rule's alerts, worst first, each with the description and what to do that are
/// its own.
fn pages(r: &Alert, now: i64) -> Table {
    let rows = r
        .pages
        .iter()
        .map(|x| {
            let more = [(&r.about, &x.about), (&r.action, &x.action)]
                .into_iter()
                .filter(|(shared, own)| shared.is_empty() && !own.is_empty())
                .map(|(_, own)| Run::new(own.full(), Tone::Dim))
                .collect();
            Row::of(vec![
                Cell::tone(&x.sev, Tone::level(x.sev_level)),
                Cell {
                    more,
                    ..Cell::new(x.what.full())
                },
                dim(&x.location),
                Cell::new(&ago(x.since, now)),
            ])
        })
        .collect();
    Table {
        pre: "",
        id: "al-pages",
        cols: vec![
            Col::new("sev", "sev", false, 0),
            Col::new("alert", "alert", false, 0).flex(NAME),
            Col::new("place", "where", false, 3),
            Col::new("since", "since", true, 2),
        ],
        rows,
        ..Table::default()
    }
}

/// Fixes: each red the triage queued as a fix in the window, open worst first then settled; a
/// failed read is the section's error, never an empty list that reads as all fixed.
fn fixes(a: &Alerts, o: &Opts) -> Built {
    if let Some(e) = a.unread("fleet-bench reds:") {
        return (
            head("fixes", None, Tone::Bad, "read failed"),
            vec![Part::Tiles {
                tiles: vec![Tile::figure("Fixes", "Read failed", Tone::Bad).noted(e.full())],
            }],
        );
    }
    let all: Vec<&Red> = a.fixes.rows().collect();
    let (mut rows, mut summary) = o.fixes.summary(&all);
    if let Some(pg) = o.fixes_page {
        table::page(
            &mut rows,
            &mut summary,
            pg,
            crate::layout::page_rows("fixes"),
        );
    }
    let empty = if summary.total == 0 {
        "No red was queued as a fix this week."
    } else if !summary.q.is_empty() || !summary.state.is_empty() {
        "No fix matches."
    } else {
        "No fix is open."
    };
    let rows = rows.iter().map(|r| Row::of(fix_cells(r, o.now))).collect();
    let says = a.fixes.summary.full();
    let t = Table {
        pre: FIXES,
        id: "al-f",
        head: None,
        hint: "search, or outcome:fixing project:dotfiles",
        view: Some(summary),
        cols: vec![
            Col::new("outcome", "outcome", false, 0),
            Col::new("row", "row", false, 2),
            Col::new("red", "red", false, 0).flex(NAME),
            Col::new("project", "project", false, 3),
            Col::new("queued", "queued", true, 4),
        ],
        rows,
        empty: Some(Shown::note_kept(empty)),
        more: None,
    };
    (
        head("fixes", Some(a.counts.fixes_open), Tone::Plain, says),
        vec![Part::table(t)],
    )
}

/// A fix's cells: its outcome, its ticket, the red with the run, session, PR and CI pages
/// `Red::links` names (a PR that names no repo stays its label), its project and age.
fn fix_cells(r: &Red, now: i64) -> Vec<Cell> {
    let links = &r.links;
    let ticket = links.iter().find(|l| l.what == "row");
    let mut more: Vec<Run> = links
        .iter()
        .filter(|l| l.what != "row")
        .map(|l| {
            let text = match l.what {
                "ci" => l.text.full().to_string(),
                w => format!("{w} {}", l.text.full()),
            };
            Run::link(&text, l.link.href())
        })
        .collect();
    more.extend(
        r.pr.as_deref()
            .unwrap_or("")
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty() && !t.starts_with("http") && !t.contains('/'))
            .map(|t| Run::new(&format!("PR {t}"), Tone::Dim)),
    );
    let mut outcome = r.result.clone();
    if let Some(c) = outcome.get_mut(..1) {
        c.make_ascii_uppercase();
    }
    vec![
        Cell::tone(&outcome, Tone::level(r.level)),
        ticket.map_or_else(
            || Cell::new("-"),
            |t| Cell {
                href: Some(t.link.href()),
                ..Cell::new(t.text.full())
            },
        ),
        Cell {
            more,
            ..Cell::new(&r.red_key)
        },
        dim(&r.project),
        Cell::new(&r.age(now)),
    ]
}

/// Watches: every one, tripped and failing first, the paused last (the reader's order). A paused
/// watch's state is the one it froze at; a quarantined one's carries "/Q".
fn watches(a: &Alerts, o: &Opts) -> Built {
    let c = &a.counts;
    let look = a.strip.get("watches").copied().unwrap_or(0);
    let says: Vec<String> = [
        (look > 0).then(|| format!("{look} of {} need a look", c.watches)),
        (c.watches_paused > 0).then(|| format!("{} paused", c.watches_paused)),
        (c.watches_quarantined > 0).then(|| format!("{} quarantined", c.watches_quarantined)),
    ]
    .into_iter()
    .flatten()
    .collect();
    let (rows, summary) = o.watches.summary(&a.watches);
    let empty = if summary.total > 0 {
        "No watch matches."
    } else {
        "No watch defined."
    };
    let rows = rows
        .iter()
        .map(|w| Row::of(watch_cells(w, o.now)))
        .collect();
    let t = Table {
        pre: WATCHES,
        id: "al-w",
        head: None,
        hint: "search, or project:dotfiles system:fleet severity:high",
        view: Some(summary),
        cols: vec![
            Col::new("name", "watch", false, 0),
            Col::new("state", "state", false, 1),
            Col::new("severity", "severity", false, 4),
            Col::new("project", "project", false, 5),
            Col::new("system", "system", false, 8),
            Col::new("since", "since", true, 2),
            Col::new("lastrun", "last run", true, 3),
            Col::new("place", "where", false, 7),
            Col::new("quarantine", "quarantine", false, 6),
        ],
        rows,
        empty: Some(Shown::note_kept(empty)),
        more: None,
    };
    let tone = Tone::warn_if(c.watches_tripped + c.watches_error > 0, Tone::Plain);
    let parts = vec![Part::Ctl(Ctl::new("sentinel", "")), Part::table(t)];
    (
        head("watches", Some(c.watches), tone, &says.join(", ")),
        parts,
    )
}

fn watch_cells(w: &Watch, now: i64) -> Vec<Cell> {
    let state = match (w.paused, &w.quarantine) {
        (true, _) => Cell::tone(&format!("paused (was {})", w.state), Tone::Warn),
        (false, Some(_)) => Cell::tone(&format!("{}/Q", w.state), Tone::Warn),
        (false, None) => Cell::tone(&w.state, Tone::level(w.level)),
    };
    // Its pause and quarantine: what it holds now, for the web's buttons.
    let hold = Ctl {
        hold: Some(WatchHold {
            paused: w.paused,
            held: w.quarantine.is_some(),
            can: w.can_quarantine(),
        }),
        ..Ctl::new("watch-hold", &w.watch)
    };
    let quarantine = match &w.quarantine {
        Some(q) => Cell {
            more: vec![Run::new(q.why.full(), Tone::Dim)],
            ctl: Some(hold),
            ..Cell::tone(&format!("until {} by {}", q.until, q.owner), Tone::Warn)
        },
        None => Cell {
            ctl: Some(hold),
            ..Cell::new("")
        },
    };
    vec![
        Cell {
            ctl: Some(Ctl::new("watch", &w.watch)),
            ..Cell::new(&w.watch)
        },
        state,
        dim(&w.severity),
        dim(&w.project),
        dim(&w.system),
        Cell::new(&when(w.since, now)),
        Cell::new(&when(w.lastrun, now)),
        dim(w.place.full()),
        quarantine,
    ]
}

/// History: the pages ntfy has not taken with their resend, then Sentinel's pages of the window,
/// newest first; every sender's are on Log's Actions.
fn history(a: &Alerts, o: &Opts) -> Built {
    let c = &a.counts;
    let mut parts = vec![];
    if let Some(Ok(spooled)) = o.pending {
        parts = pending(spooled, o);
    }
    let (rows, summary) = o.history.summary(&a.history);
    let empty = if summary.total > 0 {
        "No page matches."
    } else {
        "No alert paged this week."
    };
    parts.push(Part::table(Table {
        pre: HISTORY,
        id: "al-h",
        head: None,
        hint: "search, or verb:tripped",
        view: Some(summary),
        cols: vec![
            Col::new("when", "when", true, 1),
            Col::new("verb", "verb", false, 2),
            Col::new("text", "text", false, 0).flex(NAME),
        ],
        rows: rows
            .iter()
            .map(|x| {
                Row::of(vec![
                    Cell::new(&clock(x.at, o.now)),
                    dim(&x.verb),
                    Cell::new(x.text.full()),
                ])
            })
            .collect(),
        empty: Some(Shown::note_kept(empty)),
        more: None,
    }));
    if c.history_older > 0 {
        let older = format!(
            "+{} older on {}",
            c.history_older,
            crate::layout::bar_label("log")
        );
        parts.push(Part::Line {
            runs: vec![Run::link(
                &older,
                Link::to(LinkKind::Section, "log/actions").href(),
            )],
        });
    }
    let says = format!("pages in {} days", super::DAYS);
    (
        head(
            "history",
            Some(c.history + c.history_older),
            Tone::Plain,
            &says,
        ),
        parts,
    )
}

/// The pages ntfy has not taken: a count tile, the flush control, then their table.
fn pending(spooled: &[Pending], o: &Opts) -> Vec<Part> {
    let mut parts = vec![];
    let (rows, summary) =
        o.pending_view
            .shown_page(spooled, o.pending_page, crate::layout::page_rows("pending"));
    let n = spooled.len();
    if n > 0 {
        parts.push(Part::Tiles {
            tiles: vec![Tile::figure("Waiting for ntfy", &n.to_string(), Tone::Warn)],
        });
    }
    parts.push(Part::Ctl(Ctl {
        count: Some(n),
        ..Ctl::new("flush", "")
    }));
    if n > 0 {
        parts.push(Part::table(Table {
            pre: PENDING,
            id: "al-p",
            head: None,
            hint: "search, or priority:high",
            view: Some(summary),
            cols: vec![
                Col::new("at", "raised", true, 1),
                Col::new("priority", "priority", false, 2),
                Col::new("title", "page", false, 0).flex(NAME),
            ],
            rows: rows
                .iter()
                .map(|x| {
                    let at =
                        crate::fleet::ts(&x.at).map_or_else(|| x.at.clone(), |t| clock(t, o.now));
                    Row::of(vec![
                        Cell::new(&at),
                        dim(&x.priority),
                        Cell::new(x.title.full()),
                    ])
                })
                .collect(),
            empty: Some(Shown::note_kept("No page matches.")),
            more: None,
        }));
    }
    parts
}

#[cfg(test)]
mod tests;
