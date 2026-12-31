//! Status pages: one generated page per machine-rendered feed, beside the daily note.
//!
//! The note is the human's FOCUS surface, so anything regenerated belongs next to it rather
//! than in it - the argument `board.rs` already makes for the project board. Measured over one
//! week, 83 of 166 commits touching the daily note changed only its comms section.
//!
//! One renderer keyed by [`Feed`], so the pages cannot drift apart: a caller cannot build a
//! [`Page`] without naming a feed, and the feed fixes the frontmatter, title, both headings,
//! the cap and the sibling links.
//!
//! Two traps. `daily::remove_section` and `daily::insert_before_footer` are `pub(crate)` and
//! look applicable; both are wrong, because a page has a bare `---` as frontmatter AND above
//! its footer, so [`render`] rebuilds the whole file. And the bytes must be a function of the
//! SOURCE, never `Local::now()`: the page is compared before writing, so a wall-clock stamp
//! would defeat that. Today's date is the one exception, costing one write per page per day.

use crate::config;
use crate::md;
use agent_core::cli::Logger;
use anyhow::{Context, Result};
use chrono::Local;
use std::fs;
use std::path::{Path, PathBuf};

/// The generated feeds. A new variant gets a page path, a title, and a place in every other
/// page's footer for free.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Feed {
    Watches,
    Comms,
    Inbox,
}

impl Feed {
    pub const ALL: [Feed; 3] = [Feed::Watches, Feed::Comms, Feed::Inbox];

    pub fn title(&self) -> &'static str {
        match self {
            Feed::Watches => "Watches",
            Feed::Comms => "Comms",
            Feed::Inbox => "Inbox",
        }
    }

    /// The two headings: what needs the human, then the rest.
    pub fn sections(&self) -> (&'static str, &'static str) {
        match self {
            Feed::Inbox => ("Needs you", "Handled today"),
            _ => ("Needs attention", "Quiet"),
        }
    }

    /// A line under the stat saying what the rows' words mean, for a feed whose rows lead with
    /// a verb.
    pub fn guide(&self) -> Option<&'static str> {
        match self {
            Feed::Inbox => Some(
                "filed: made a new row - joined: an open row already asked it - planned: goal, approach and checks added - added: a session put a new row on your sheet - moved: sent to a project's inbox to wait there - left: not filed, so it waits in the outbox for you to rewrite or delete - refused: intake could not write it; an outbox line shows why, the rest are in `notes log`",
            ),
            _ => None,
        }
    }

    /// Whether rows in the second bucket show their sub-lines. A healthy watch's `at:` and
    /// `do:` are noise; a planned inbox row's `added:` says what the planner wrote.
    pub fn quiet_detail(&self) -> bool {
        matches!(self, Feed::Inbox)
    }

    pub fn slug(&self) -> &'static str {
        match self {
            Feed::Watches => "watches",
            Feed::Comms => "comms",
            Feed::Inbox => "inbox",
        }
    }

    /// Rows allowed under `## Needs attention` before the rest are counted off. A glance
    /// surface listing sixty things is a list, not a glance.
    pub fn attention_cap(&self) -> usize {
        match self {
            Feed::Watches => 20,
            Feed::Comms => 10,
            Feed::Inbox => 20,
        }
    }
}

/// One item on a page.
///
/// Structured on the axes the renderer decides - bucket, order, indents - and not beyond them.
/// Forcing a watch and an email into one struct would be a shape each feed works around; what
/// matters is that bucketing, ordering and capping happen exactly once, here.
pub struct Row {
    /// True files the row under `## Needs attention`, false under `## Quiet`.
    pub attention: bool,
    /// Rank then name, sorted before rendering so page order is stable across runs.
    pub sort: (u8, String),
    /// Bullet text, without its leading `- `.
    pub head: String,
    /// Sub-bullets rendered `- {label}: {value}`; empty values are dropped.
    pub detail: Vec<(String, String)>,
}

/// A page's content before rendering.
pub struct Page {
    pub feed: Feed,
    /// Italic lead line, already carrying its own freshness stamp when the source has one.
    pub stat: Option<String>,
    pub rows: Vec<Row>,
    /// Sections above the attention bucket, for what the human opens the page to read first
    /// (the inbox's Reports); one with no lines is left out.
    pub head: Vec<Section>,
    /// Sections between the attention bucket and the quiet one, for what waits on the human but
    /// is not an event of the feed; one with no lines is left out.
    pub lead: Vec<Section>,
    /// Sections after the two buckets, each a heading and its bullet lines (without `- `);
    /// one with no lines is left out.
    pub more: Vec<(String, Vec<String>)>,
}

/// A lead section: its heading, a guide line under it saying what to do, and its bullet lines
/// (without `- `).
pub struct Section {
    pub heading: String,
    pub guide: Option<String>,
    pub lines: Vec<String>,
}

/// Where a feed's page lives: `<root>/status/<slug>.md`.
///
/// ORG-LOCAL, the opposite of `board::board_path` and for the opposite reason. All three feeds
/// are already per-profile, so one shared address would let `notes --profile bnb today`
/// overwrite personal's comms page with bnb's mail.
///
/// Derived, not configured: a second config key is a second thing to get wrong, and
/// `board::agent_board_path` sets the precedent.
pub fn page_path(root: &Path, feed: Feed) -> PathBuf {
    root.join("status").join(format!("{}.md", feed.slug()))
}

/// A `[[wikilink]]`, or empty when the target cannot be linked.
///
/// `config::wikilink` returns the path UNCHANGED when it is not under `root`, so an absolute
/// or `..`-escaping result means "outside the vault". Same guard as `board::link_for`.
fn link(root: &Path, target: &Path, label: &str) -> String {
    let t = config::wikilink(root, target);
    if t.is_empty() || t.starts_with("..") || t.starts_with('/') {
        return String::new();
    }
    format!("[[{t}|{label}]]")
}

/// Render a page. Pure, and takes paths rather than a `Profile` so the link rule is testable
/// without a configured vault - the split `board::link_for` already uses.
/// A page is `generated: true`, as the board feeds are: every host renders its own, so store-sync's
/// `derived` driver keeps one side's copy whole instead of stopping the sync on a text conflict.
pub fn render(root: &Path, daily_dir: &Path, page: &Page) -> String {
    let feed = page.feed;
    let mut s = format!(
        "---\nid: status-{}\ngenerated: true\ntags: [status]\n---\n\n# {}\n\n",
        feed.slug(),
        feed.title()
    );

    if let Some(stat) = &page.stat {
        s.push_str(&format!("_{stat}_\n\n"));
    }
    if let Some(guide) = feed.guide() {
        s.push_str(&format!("{guide}\n\n"));
    }

    let mut rows: Vec<&Row> = page.rows.iter().collect();
    rows.sort_by(|a, b| a.sort.cmp(&b.sort));
    let (attention, quiet): (Vec<&Row>, Vec<&Row>) = rows.into_iter().partition(|r| r.attention);

    for sec in page.head.iter().filter(|x| !x.lines.is_empty()) {
        push_section(&mut s, sec);
        s.push('\n');
    }

    let cap = feed.attention_cap();
    let (needs, rest) = feed.sections();
    s.push_str(&format!("## {needs}\n"));
    if attention.is_empty() {
        s.push_str("_Nothing needs you._\n");
    } else {
        for r in attention.iter().take(cap) {
            push_row(&mut s, r);
        }
        if attention.len() > cap {
            s.push_str(&format!("- ... and {} more\n", attention.len() - cap));
        }
    }

    for sec in page.lead.iter().filter(|x| !x.lines.is_empty()) {
        s.push('\n');
        push_section(&mut s, sec);
    }

    s.push_str(&format!("\n## {rest}\n"));
    if quiet.is_empty() {
        s.push_str("_Nothing._\n");
    } else {
        for r in &quiet {
            if feed.quiet_detail() {
                push_row(&mut s, r);
            } else {
                s.push_str(&format!("- {}\n", r.head));
            }
        }
    }
    for (heading, lines) in page.more.iter().filter(|(_, l)| !l.is_empty()) {
        s.push_str(&format!("\n## {heading}\n"));
        for l in lines {
            s.push_str(&format!("- {l}\n"));
        }
    }

    let today = Local::now().date_naive().format("%Y-%m-%d").to_string();
    let daily = daily_dir.join(format!("{today}.md"));
    let mut links: Vec<String> = Vec::new();
    let back = link(root, &daily, "today");
    if !back.is_empty() {
        links.push(back);
    }
    for f in Feed::ALL.iter().filter(|f| **f != feed) {
        let l = link(root, &page_path(root, *f), f.title());
        if !l.is_empty() {
            links.push(l);
        }
    }
    s.push_str(&format!("\n---\n{}\n", links.join(" - ")));
    s
}

/// A section's heading, its guide line and its bullets.
fn push_section(s: &mut String, sec: &Section) {
    s.push_str(&format!("## {}\n", sec.heading));
    if let Some(g) = &sec.guide {
        s.push_str(&format!("{g}\n\n"));
    }
    for l in &sec.lines {
        s.push_str(&format!("- {l}\n"));
    }
}

/// A row's bullet and its non-empty `- label: value` sub-bullets.
fn push_row(s: &mut String, r: &Row) {
    s.push_str(&format!("- {}\n", r.head));
    for (label, value) in &r.detail {
        if !value.is_empty() {
            s.push_str(&format!("  - {label}: {value}\n"));
        }
    }
}

/// What [`publish`] did, so a caller can tell whether it is safe to strip the old section.
#[derive(PartialEq, Eq, Debug)]
pub enum Outcome {
    Written,
    Unchanged,
    Skipped(&'static str),
}

/// Render and write a page, only when the bytes change.
///
/// `source_present` is the cross-machine guard. The vault git-syncs between machines on a 5 min
/// timer and `store-sync --store notes` aborts the merge on a conflict and stops syncing until a
/// human resolves it, so two machines disagreeing about one page wedges the sync rather than
/// merely churning. A machine not hosting a feed's source leaves that page alone.
///
/// Two invariants hold structurally, surviving a caller that forgets the guard: nothing here
/// deletes a page, and an empty render never truncates a page that already has content.
pub fn publish(
    root: &Path,
    daily_dir: &Path,
    log: &Logger,
    page: &Page,
    source_present: bool,
) -> Result<Outcome> {
    if !source_present {
        return Ok(Outcome::Skipped("source not on this machine"));
    }
    let path = page_path(root, page.feed);
    // A page is generated, so an unreadable one is stale and rewritten, but the guard below
    // counts it as content: an empty render never replaces what it could not read.
    let existing = agent_core::files::read_or_empty(&path);
    let has_content = !existing.as_ref().is_ok_and(|c| c.trim().is_empty());

    if page.rows.is_empty() && page.stat.is_none() && has_content {
        return Ok(Outcome::Skipped("empty render, page has content"));
    }

    let rendered = render(root, daily_dir, page);
    if existing.is_ok_and(|c| c == rendered) {
        return Ok(Outcome::Unchanged);
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating status dir {}", parent.display()))?;
    }
    md::write_atomic(&path, &rendered).with_context(|| format!("writing {}", path.display()))?;
    log.info(
        "status",
        &format!("wrote {} row(s) to {}", page.rows.len(), path.display()),
    );
    Ok(Outcome::Written)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/tmp/notes-status-root";

    fn root() -> PathBuf {
        PathBuf::from(ROOT)
    }

    fn daily() -> PathBuf {
        PathBuf::from(ROOT).join("journal/daily")
    }

    fn row(attention: bool, rank: u8, name: &str, head: &str) -> Row {
        Row {
            attention,
            sort: (rank, name.to_string()),
            head: head.to_string(),
            detail: Vec::new(),
        }
    }

    /// The property the whole change rests on: identical source renders identical bytes, so
    /// compare-then-write can decline to write. A wall-clock stamp breaks this silently.
    #[test]
    fn render_is_byte_stable_across_runs() {
        let page = Page {
            feed: Feed::Watches,
            head: Vec::new(),
            lead: Vec::new(),
            more: Vec::new(),
            stat: Some("10 watches - 8 OK, 2 tripped".into()),
            rows: vec![
                row(true, 0, "deploy-drift", "TRIP deploy-drift"),
                row(false, 1, "pmp-api-health", "OK pmp-api-health (http, 5m)"),
            ],
        };
        let once = render(&root(), &daily(), &page);
        let twice = render(&root(), &daily(), &page);
        assert_eq!(once, twice, "identical input must render byte-stable");
    }

    #[test]
    fn tripped_rows_sort_above_quiet_ones() {
        let page = Page {
            feed: Feed::Watches,
            head: Vec::new(),
            lead: Vec::new(),
            more: Vec::new(),
            stat: None,
            rows: vec![
                row(false, 1, "pmp-api-health", "OK pmp-api-health"),
                row(true, 0, "deploy-drift", "TRIP deploy-drift"),
            ],
        };
        let out = render(&root(), &daily(), &page);
        let quiet = out.find("## Quiet").unwrap();
        assert!(
            out.find("## Needs attention").unwrap() < quiet,
            "Needs attention must lead:\n{out}"
        );
        assert!(
            out.find("TRIP deploy-drift").unwrap() < quiet,
            "a tripped watch belongs under Needs attention:\n{out}"
        );
        assert!(
            out.find("OK pmp-api-health").unwrap() > quiet,
            "a healthy watch belongs under Quiet:\n{out}"
        );
    }

    /// Pins the two-`---` shape, so a later refactor cannot start section-surgering a page
    /// with `daily::remove_section`, which stops at the first bare `---`.
    #[test]
    fn page_has_frontmatter_and_a_footer_rule() {
        let page = Page {
            feed: Feed::Comms,
            lead: Vec::new(),
            more: Vec::new(),
            stat: Some("57 unread".into()),
            rows: vec![],
            head: vec![],
        };
        let out = render(&root(), &daily(), &page);
        assert!(
            out.starts_with("---\nid: status-comms\ngenerated: true\ntags: [status]\n---\n"),
            "{out}"
        );
        assert_eq!(
            out.matches("\n---\n").count(),
            2,
            "frontmatter plus footer:\n{out}"
        );
        assert!(
            out.contains("[[status/watches|Watches]]"),
            "siblings linked:\n{out}"
        );
        assert!(!out.contains("[[status/comms"), "no self-link:\n{out}");
    }

    /// A head section renders above Needs attention; an empty one is left out.
    #[test]
    fn head_sections_lead_the_page_and_an_empty_one_is_dropped() {
        let sec = |h: &str, lines: Vec<String>| Section {
            heading: h.into(),
            guide: Some("Read these.".into()),
            lines,
        };
        let page = Page {
            feed: Feed::Inbox,
            stat: None,
            rows: vec![row(true, 0, "a", "an ask")],
            head: vec![
                sec("Reports", vec!["[[r|R]]: one".into()]),
                sec("Empty", vec![]),
            ],
            lead: Vec::new(),
            more: Vec::new(),
        };
        let out = render(&root(), &daily(), &page);
        assert!(
            out.contains("## Reports\nRead these.\n\n- [[r|R]]: one\n\n## Needs you\n- an ask\n"),
            "{out}"
        );
        assert!(!out.contains("## Empty"), "{out}");
    }

    #[test]
    fn attention_rows_are_capped_and_the_remainder_counted() {
        let rows: Vec<Row> = (0..15)
            .map(|i| row(true, 0, &format!("m{i:02}"), &format!("ACTION mail {i}")))
            .collect();
        let page = Page {
            feed: Feed::Comms,
            lead: Vec::new(),
            more: Vec::new(),
            stat: None,
            rows,
            head: vec![],
        };
        let out = render(&root(), &daily(), &page);
        assert!(
            out.contains("- ... and 5 more"),
            "cap of 10 applies:\n{out}"
        );
    }

    /// A link out of the vault must not become a dangling wikilink.
    #[test]
    fn an_unlinkable_target_is_dropped_not_dangled() {
        assert_eq!(
            link(Path::new("/a"), Path::new("/b/c.md"), "c"),
            "",
            "a target outside root must not be linked"
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("notes-status-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn logger(d: &Path) -> Logger {
        Logger::new(d.join("log"), false)
    }

    fn watches(stat: Option<&str>, rows: Vec<Row>) -> Page {
        Page {
            feed: Feed::Watches,
            lead: Vec::new(),
            more: Vec::new(),
            stat: stat.map(str::to_string),
            rows,
            head: vec![],
        }
    }

    /// Compare-then-write, which is the entire reason these pages exist. `board::write_one`
    /// writes unconditionally; copying that here would move the churn instead of ending it.
    #[test]
    fn publish_writes_once_then_declines() {
        let d = scratch("once");
        let log = logger(&d);
        let page = watches(Some("1 watch - 1 OK"), vec![row(false, 1, "a", "OK a")]);

        assert_eq!(
            publish(&d, &d.join("journal/daily"), &log, &page, true).unwrap(),
            Outcome::Written
        );
        assert_eq!(
            publish(&d, &d.join("journal/daily"), &log, &page, true).unwrap(),
            Outcome::Unchanged,
            "unchanged source must not rewrite the page"
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// The cross-machine guard. The vault git-syncs on a 5 min timer and the sync script aborts
    /// its rebase and exits on conflict, so a machine that does not host the source must not
    /// touch the page at all - not write it, and above all not blank it.
    #[test]
    fn publish_leaves_the_page_alone_when_the_source_is_absent() {
        let d = scratch("guard");
        let log = logger(&d);
        let path = page_path(&d, Feed::Watches);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "written by another machine\n").unwrap();

        let out = publish(
            &d,
            &d.join("journal/daily"),
            &log,
            &watches(None, vec![]),
            false,
        )
        .unwrap();
        assert!(matches!(out, Outcome::Skipped(_)), "got {out:?}");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "written by another machine\n",
            "a machine without the source must not touch the page"
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// Belt to the guard's braces: even WITH the source present, an empty render must not
    /// truncate a page that already says something. This holds structurally, so it survives a
    /// caller that forgets the guard entirely.
    #[test]
    fn publish_never_blanks_a_page_that_has_content() {
        let d = scratch("blank");
        let log = logger(&d);
        let path = page_path(&d, Feed::Watches);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "real content\n").unwrap();

        let out = publish(
            &d,
            &d.join("journal/daily"),
            &log,
            &watches(None, vec![]),
            true,
        )
        .unwrap();
        assert!(matches!(out, Outcome::Skipped(_)), "got {out:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "real content\n");
        let _ = fs::remove_dir_all(&d);
    }
}
