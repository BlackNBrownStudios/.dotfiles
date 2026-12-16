//! The project page's overview and its section builders.

use super::*;

/// Overview's Needs you groups: the work's (the page's), then each department's
/// (`Product::need_groups`), so what is critical anywhere is on the page's first tab.
pub(super) fn need_groups(pg: &Page, prod: Option<&departments::Product>) -> Vec<NeedGroup> {
    let mut out = pg.need_groups.clone();
    out.extend(prod.map(|pr| pr.need_groups()).unwrap_or_default());
    out
}

/// The inner tab a Needs you group acts on, as ` (Title)`: Stage, or its department.
pub(super) fn need_to(kind: &str) -> String {
    let id = kind.strip_prefix("dept:").unwrap_or(kind);
    match layout::project_target(id) {
        Some((i, None)) if kind == "stage" => format!("  ({})", i.title),
        Some((i, Some(d))) if kind != id => format!(
            "  ({} > {})",
            i.title,
            layout::PROJECT_DEPTS
                .iter()
                .find(|x| x.id == d)
                .map_or(d, |x| x.title)
        ),
        _ => String::new(),
    }
}

/// Why Overview lacks the department needs a typed page should have: Coverage not read yet,
/// or read without this product. None when they are there or the page has no departments.
pub(super) fn dept_note(pv: &ProjView, cov: Option<&Coverage>, key: &str) -> Option<String> {
    if pv.tabs.is_empty() || cov.is_some_and(|c| c.product(key).is_some()) {
        return None;
    }
    Some(match cov {
        None => "departments: reading...".into(),
        Some(c) if c.says.is_empty() => format!("departments not read: {key} is not in Coverage"),
        Some(c) => format!(
            "departments not read: {}",
            c.says
                .iter()
                .map(hub_core::display::Shown::full)
                .collect::<Vec<_>>()
                .join(" ")
        ),
    })
}

/// Overview: what needs the human (each group's head, its items with `F`, and why the
/// departments' are missing), what is in flight, and one table row per system, the selected one
/// marked; and the line it is on.
pub(super) fn overview(
    c: &Card,
    pg: &Page,
    prod: Option<&departments::Product>,
    dept_note: Option<&str>,
    pv: &ProjView,
    p: Palette,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let groups = need_groups(pg, prod);
    let n: usize = groups.iter().map(|g| g.items.len()).sum();
    let keys = match (n, pv.needs) {
        (0, _) => "",
        (_, false) => "  F lists them",
        (_, true) => "  F folds them",
    };
    let says = if n == 0 {
        "nothing".to_string()
    } else {
        n.to_string()
    };
    let mut out = vec![sec_head("NEEDS YOU", &says, keys, p, w)];
    for g in &groups {
        let to = need_to(&g.kind);
        out.extend(wrapped(
            "  ",
            &format!("{}{to}", g.says.full()),
            p.warn(),
            p,
            w,
        ));
        if pv.needs {
            for i in &g.items {
                out.extend(wrapped("      ", i.full(), Default::default(), p, w));
            }
        }
    }
    if let Some(s) = dept_note {
        out.extend(wrapped("  ", s, p.dim(), p, w));
    }
    out.push(Line::raw(""));
    out.push(sec_head("IN FLIGHT", &projects::counts(c), "", p, w));
    // The Running table is the Flow tab's, filtered to the project: the page links to it.
    let flight = projects::flight_line(c);
    let to = flight.link.tab_args().map_or(String::new(), |(t, a)| {
        format!("  (hub --tab {t} --q '{a}')")
    });
    out.extend(wrapped(
        "  ",
        &format!("{}{to}", flight.says()),
        p.dim(),
        p,
        w,
    ));
    out.push(Line::raw(""));
    out.push(sec_head(
        "SYSTEMS",
        pg.systems_says.full(),
        "  j/k pick, Enter opens Deliverables filtered to it",
        p,
        w,
    ));
    if pg.systems.is_empty() {
        out.push(Line::styled("  No systems.", p.dim()));
        return (out, None);
    }
    let sel = pv.sys.min(pg.systems.len() - 1);
    let mut t = Table {
        header: SYS_HEADER.to_vec(),
        rows: pg.systems.iter().map(|s| sys_row(s, p)).collect(),
        keep: vec![0, 1, 4, 5, 7, 2, 6, 3],
        right: vec![1, 2, 3, 4, 5, 6],
        cap: vec![(7, 40)],
        ..Default::default()
    }
    .fit(w, p.head());
    let at = out.len() + sel + 1;
    if let Some(l) = t.get_mut(sel + 1) {
        l.style = p.sel();
    }
    out.append(&mut t);
    (out, Some(at))
}

/// Stage: the next stage's checks not met, failing first, then a human's, then the rest.
pub(super) fn stage(pg: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![sec_head("NEXT STAGE", pg.next_says.full(), "", p, w)];
    for r in &pg.next_rows {
        out.extend(wrapped(
            &format!("  {:<6} ", r.result),
            &format!("{} ({})", r.requirement.full(), r.stage),
            warn_if(r.result == "FAIL", p),
            p,
            w,
        ));
    }
    out
}

/// Releases (`hub_core::project_releases`): the versions on the line newest first, the apps with
/// a line as Releases > Apps words them, then the Legacy fold, its items listed with `F`.
pub(super) fn releases(pg: &Page, pv: &ProjView, p: Palette, w: usize) -> Vec<Line<'static>> {
    use hub_core::project_releases::{AppLine, Version};
    let t = &pg.release_tab;
    let ver = |v: &Version| -> Vec<Cell> {
        vec![
            v.version.clone().into(),
            cell(v.status.clone(), crate::releases::alert(v.level, p)),
            cell(v.line_text.full().to_string(), p.dim()),
            v.progress_text.full().to_string().into(),
            cell(v.cut_text.full().to_string(), p.dim()),
        ]
    };
    let app = |a: &AppLine| -> Vec<Cell> {
        vec![
            a.app.clone().into(),
            cell(
                a.status_text.full().to_string(),
                crate::releases::alert(a.level, p),
            ),
            a.live_text.full().to_string().into(),
            cell(a.released_text.full().to_string(), p.dim()),
            cell(a.line_text.full().to_string(), p.dim()),
        ]
    };
    let vers = |vs: &[Version]| {
        Table {
            header: vec!["VERSION", "STATUS", "LINE", "ROWS", "CUT"],
            rows: vs.iter().map(ver).collect(),
            keep: vec![0, 1, 3, 2, 4],
            flex: Some(4),
            ..Default::default()
        }
        .fit(w, p.head())
    };
    let apps = |as_: &[AppLine]| {
        Table {
            header: vec!["APP", "STATUS", "DEPLOYED", "RELEASED", "LINE"],
            rows: as_.iter().map(app).collect(),
            keep: vec![0, 1, 2, 3, 4],
            flex: Some(2),
            ..Default::default()
        }
        .fit(w, p.head())
    };
    let mut out = vec![sec_head(
        "VERSIONS",
        &t.versions.len().to_string(),
        "  hub tab releases versions/<project>/<v> opens one",
        p,
        w,
    )];
    for e in &t.errors {
        out.extend(wrapped("  ", e.full(), p.bad(), p, w));
    }
    out.extend(wrapped("  ", t.line_text.full(), p.dim(), p, w));
    for e in &t.elsewhere {
        out.extend(wrapped("  ", e.text.full(), Default::default(), p, w));
    }
    if !t.versions.is_empty() {
        out.extend(vers(&t.versions));
    }
    out.push(Line::raw(""));
    out.push(sec_head("APPS", &t.apps.len().to_string(), "", p, w));
    if t.apps.is_empty() {
        out.push(Line::styled("  No app on a release line.", p.dim()));
    } else {
        out.extend(apps(&t.apps));
    }
    let n = t.legacy_versions.len() + t.legacy_apps.len();
    if n == 0 {
        return out;
    }
    let keys = if pv.legacy {
        "  F folds them"
    } else {
        "  F lists them"
    };
    out.push(Line::raw(""));
    out.push(sec_head("LEGACY", t.legacy_says.full(), keys, p, w));
    if pv.legacy {
        if !t.legacy_versions.is_empty() {
            out.extend(vers(&t.legacy_versions));
        }
        if !t.legacy_apps.is_empty() {
            out.extend(apps(&t.legacy_apps));
        }
    }
    out
}

/// Activity: the shipped versions, the dev timeline and the agent's status note.
pub(super) fn activity(c: &Card, pg: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![sec_head("SHIPPED", pg.shipped_says.full(), "", p, w)];
    for s in &pg.shipped {
        out.extend(wrapped("  ", s.full(), Default::default(), p, w));
    }
    if let Some(t) = &pg.timeline {
        out.push(Line::raw(""));
        out.push(sec_head("TIMELINE", t.says.text(), "", p, w));
        for n in &t.notes {
            out.extend(wrapped("  ", n, p.dim(), p, w));
        }
        for l in &t.lines {
            out.push(clip_line(
                Line::styled(format!("  {}", l.line), crate::releases::alert(l.level, p)),
                w,
            ));
        }
        let shown = t.lines.len();
        out.extend(crate::fmt::older(shown + t.older, shown, p));
    }
    out.push(Line::raw(""));
    out.push(sec_head("AGENT NOTE", &projects::note_says(c), "", p, w));
    if let Some(h) = &c.status.headline {
        out.extend(wrapped("  ", h.full(), p.dim(), p, w));
    }
    // The labelled lines as a key table: the label padded to the widest, the value wrapped under itself.
    let key = c
        .status
        .rows
        .iter()
        .map(|f| f.label.text().len())
        .max()
        .unwrap_or(0);
    for f in &c.status.rows {
        let lead = format!("  {:<key$}  ", f.label.text());
        out.extend(wrapped(&lead, f.value.full(), p.dim(), p, w));
    }
    out
}

/// A doc list as `path  title  day` lines under a head: the first `KNOWLEDGE_SHOWN`, then how
/// many more the page holds (the CLI lists every entry).
pub(super) fn doc_lines(
    head: &str,
    docs: &[hub_core::space::Doc],
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let mut out = vec![sec_head(head, &docs.len().to_string(), "", p, w)];
    for d in docs.iter().take(KNOWLEDGE_SHOWN) {
        let day = if d.modified.is_empty() {
            String::new()
        } else {
            format!("  {}", d.modified)
        };
        out.push(clip_line(
            Line::styled(
                format!(
                    "  {}  {}{day}",
                    d.path,
                    d.title.as_ref().map_or("", Shown::full)
                ),
                p.dim(),
            ),
            w,
        ));
    }
    out.extend(crate::fmt::older(
        docs.len(),
        docs.len().min(KNOWLEDGE_SHOWN),
        p,
    ));
    out
}

/// Rows each Knowledge list shows before `+N older`.
pub(super) const KNOWLEDGE_SHOWN: usize = 12;

/// Knowledge (`hub_core::space`, agent-web's Knowledge tab): the project's lab docs, repo docs and
/// ADRs, agent plans, lessons, sessions, knowledge notes, open asks and queue items in one place,
/// then its cadence and tracker. A section with nothing says `0`, never an error.
/// Home's Needs you is the one list of asks: the project's open asks are a count pointing there.
fn asks_head(n: usize, p: Palette, w: usize) -> Line<'static> {
    let on_home = if n == 0 { "" } else { "  on Home's Needs you" };
    sec_head("OPEN ASKS", &n.to_string(), on_home, p, w)
}

pub(super) fn knowledge(pg: &Page, p: Palette, w: usize) -> Vec<Line<'static>> {
    let Some(s) = &pg.space else {
        return vec![Line::styled(
            "  the knowledge space could not be read (see the page's errors)",
            p.dim(),
        )];
    };
    let mut out = vec![];
    if let Some(h) = &s.status.headline {
        out.push(sec_head("STATUS", &s.status.date, "", p, w));
        out.extend(wrapped("  ", h.full(), p.dim(), p, w));
        out.push(Line::raw(""));
    }
    out.push(sec_head(
        "CADENCE",
        &hub_core::space::cadence_says(&s.cadence),
        "",
        p,
        w,
    ));
    let t = &s.tracker;
    let tracker = [t.system.as_deref().unwrap_or("none").to_string()]
        .into_iter()
        .chain(t.urls.iter().cloned())
        .collect::<Vec<_>>()
        .join("  ");
    out.extend(wrapped("  tracker  ", &tracker, p.dim(), p, w));
    out.push(Line::raw(""));
    out.extend(doc_lines(
        "LAB DOCS",
        &[&s.lab.core[..], &s.lab.docs[..]].concat(),
        p,
        w,
    ));
    if let Some(r) = &s.repo {
        out.push(Line::raw(""));
        out.extend(doc_lines("REPO DOCS", &r.docs, p, w));
        out.push(Line::raw(""));
        out.extend(doc_lines("ADRS", &r.adrs, p, w));
        out.push(Line::raw(""));
        out.push(sec_head("CHANGELOG", &r.repo, "", p, w));
        for l in r.changelog_head.iter().take(KNOWLEDGE_SHOWN) {
            out.push(clip_line(Line::styled(format!("  {l}"), p.dim()), w));
        }
    }
    let a = &s.agent;
    out.push(Line::raw(""));
    out.extend(doc_lines("PLANS", &a.plans, p, w));
    out.push(Line::raw(""));
    let les = &a.lessons;
    out.push(sec_head(
        "LESSONS",
        &format!(
            "{}  {}",
            les.count,
            les.path.as_deref().unwrap_or("no lessons file")
        ),
        "",
        p,
        w,
    ));
    out.push(Line::raw(""));
    out.extend(doc_lines("SESSIONS", &a.sessions, p, w));
    out.push(Line::raw(""));
    out.extend(doc_lines("OUTCOMES", &a.outcomes, p, w));
    out.push(Line::raw(""));
    out.push(sec_head(
        "KNOWLEDGE NOTES",
        &s.knowledge.len().to_string(),
        "",
        p,
        w,
    ));
    for n in s.knowledge.iter().take(KNOWLEDGE_SHOWN) {
        out.push(clip_line(
            Line::styled(
                format!(
                    "  {:<11} {}  {}",
                    n.why,
                    n.path,
                    n.title.as_ref().map_or("", Shown::full)
                ),
                p.dim(),
            ),
            w,
        ));
    }
    out.extend(crate::fmt::older(
        s.knowledge.len(),
        s.knowledge.len().min(KNOWLEDGE_SHOWN),
        p,
    ));
    out.push(Line::raw(""));
    out.push(asks_head(s.asks.len(), p, w));
    out.push(Line::raw(""));
    out.push(sec_head("QUEUE", &s.queue.len().to_string(), "", p, w));
    for i in s.queue.iter().take(KNOWLEDGE_SHOWN) {
        // The state as the web tab shows it: the serialized, lowercase word.
        let state = format!("{:?}", i.state).to_lowercase();
        out.extend(wrapped(
            &format!("  {}  ", i.slug),
            &format!("{state}  {}", i.title.full()),
            p.dim(),
            p,
            w,
        ));
    }
    out.extend(crate::fmt::older(
        s.queue.len(),
        s.queue.len().min(KNOWLEDGE_SHOWN),
        p,
    ));
    for e in &s.errors {
        out.extend(wrapped("  ", e.full(), p.dim(), p, w));
    }
    out
}
