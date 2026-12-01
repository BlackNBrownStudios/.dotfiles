//! briefing, refs and the footer

use super::*;

/// The morning briefing's file stem under a day's refs dir. Written by `agentctl-briefing`.
pub(super) const BRIEFING: &str = "briefing";

/// A day's refs note `stem` (BRIEFING, SHIPPED): its file and the wikilink target that names it.
pub(super) fn refs_note(p: &Profile, day: &str, stem: &str) -> (std::path::PathBuf, String) {
    (
        p.refs.join(day).join(format!("{stem}.md")),
        format!("{}/{day}/{stem}", p.refs_rel),
    )
}

/// The day's briefing: its file and the wikilink target that names it.
pub(crate) fn briefing(p: &Profile, day: &str) -> (std::path::PathBuf, String) {
    refs_note(p, day, BRIEFING)
}
/// The day log's file stem under today's refs dir. Written by `day-log`.
pub(super) const SHIPPED: &str = "shipped";

/// The channels comms-lint grades, whose `[channel.morning] max_lines` caps `## Morning`.
const CHANNELS: &str = include_str!("../../../../../.config/comms-lint/channels.toml");
/// The lines `## Morning` always writes: outbox, inbox, briefing, shipped, knowledge.
const MORNING_FIXED: usize = 5; // mechanism: the count of lines morning_section writes

/// The briefing's Needs you items `## Morning` copies: what `[channel.morning] max_lines` leaves
/// after its fixed lines.
pub(super) fn morning_items() -> usize {
    let max = toml::from_str::<toml::Table>(CHANNELS)
        .ok()
        .and_then(|t| {
            t.get("channel")?
                .get("morning")?
                .get("max_lines")?
                .as_integer()
        })
        .expect("channels.toml has [channel.morning] max_lines");
    usize::try_from(max)
        .unwrap_or(0)
        .saturating_sub(MORNING_FIXED)
}

/// `## Morning`: what happened while you were away, below Notes and Focus. It leads with the
/// two intake links, the outbox to post to and the inbox page saying what the sweep did with
/// each line, count-free so a sweep never rewrites the note. Then the briefing's link and its
/// top `morning_items()` "Needs you" items (its headline is the line under the title,
/// `briefing_line`), YESTERDAY's day log headline (today's log is a partial day until it
/// ends), then what the knowledge engine compiled since the last note listed it.
pub(super) fn morning_section(p: &Profile, prev_note: Option<&str>, today: NaiveDate) -> String {
    let today_s = today.format("%Y-%m-%d").to_string();
    let (briefing, link) = briefing(p, &today_s);
    let mut s = String::from("## Morning\n");
    // The outbox is cross-org like the board, so linked against the vault, and made when
    // missing so the link opens a file the sweep reads. The inbox page is this org's own.
    if let Err(e) = crate::outbox::ensure(p) {
        eprintln!("notes: could not create {}: {e}", p.outbox.display());
    }
    s.push_str(&format!(
        "- Outbox: [[{}]]\n",
        config::wikilink(&p.vault, &p.outbox)
    ));
    let inbox = config::wikilink(&p.root, &status::page_path(&p.root, status::Feed::Inbox));
    s.push_str(&format!("- Inbox: [[{inbox}]]\n"));
    match fs::read_to_string(&briefing) {
        Ok(text) => s.push_str(&briefing_lines(&link, &text)),
        Err(_) => s.push_str("- Briefing: not written yet\n"),
    }
    // Yesterday's day log, as one line: its first sentence is the count of what merged. Today's
    // log is the partial day since midnight, so the briefing's "Yesterday N PRs" would disagree.
    let yesterday = today
        .pred_opt()
        .unwrap_or(today)
        .format("%Y-%m-%d")
        .to_string();
    let (shipped, link) = refs_note(p, &yesterday, SHIPPED);
    match fs::read_to_string(shipped) {
        Ok(text) => {
            let first = crate::knowledge_gate::body(&text)
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('#'))
                .map(|l| l.split(". ").next().unwrap_or(l).trim_end_matches('.'))
                .unwrap_or("");
            s.push_str(format!("- Shipped: [[{link}]] {first}").trim_end());
            s.push('\n');
        }
        Err(_) => s.push_str("- Shipped: not written yet\n"),
    }
    s.push_str(&crate::knowledge::morning_lines(p, prev_note, today));
    s
}

/// The briefing's link line and its top `morning_items()` Needs you items as sent; the rest are
/// counted on the link line, never re-cut.
fn briefing_lines(link: &str, text: &str) -> String {
    let lines = md::section_lines(text, "Needs you").unwrap_or_default();
    let items: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.strip_prefix("- "))
        .map(str::trim)
        .filter(|b| !b.is_empty() && *b != "nothing")
        .collect();
    let shown = morning_items();
    let more = items.len().saturating_sub(shown);
    let mut s = if more > 0 {
        format!("- Briefing: [[{link}]], {more} more there\n")
    } else {
        format!("- Briefing: [[{link}]]\n")
    };
    for body in items.iter().take(shown) {
        s.push_str(&format!("  - {body}\n"));
    }
    s
}

/// The line directly under the `# <date>` title: `Briefing: <As of headline> [[link]]`. `None`
/// until the briefing is written, so the note never shows a line it cannot back.
pub(super) fn briefing_line(p: &Profile, day: &str) -> Option<String> {
    let (file, link) = briefing(p, day);
    let text = fs::read_to_string(file).ok()?;
    let headline = text
        .lines()
        .find(|l| l.starts_with("As of "))
        .unwrap_or("")
        .trim();
    Some(if headline.is_empty() {
        format!("Briefing: [[{link}]]")
    } else {
        format!("Briefing: {headline} [[{link}]]")
    })
}

/// Put `line` (or nothing) directly under the `# ` title, replacing the `Briefing: ` line an
/// earlier render left there. A note without a title is left alone.
pub(super) fn set_title_line(content: &str, line: Option<&str>) -> String {
    let mut lines: Vec<&str> = content.lines().collect();
    // A `# ` line inside the front matter is a YAML comment, not the title.
    let body = if lines.first() == Some(&"---") {
        lines
            .iter()
            .skip(1)
            .position(|l| *l == "---")
            .map_or(0, |i| i + 2)
    } else {
        0
    };
    let Some(title) = lines
        .iter()
        .skip(body)
        .position(|l| l.starts_with("# "))
        .map(|i| i + body)
    else {
        return content.to_string();
    };
    let at = title + 2;
    if lines.get(title + 1) == Some(&"")
        && lines.get(at).is_some_and(|l| l.starts_with("Briefing: "))
    {
        lines.remove(at);
        if lines.get(at) == Some(&"") {
            lines.remove(at);
        }
    }
    if let Some(line) = line {
        if lines.get(title + 1) != Some(&"") {
            lines.insert(title + 1, "");
        }
        lines.insert(at, "");
        lines.insert(at, line);
    }
    let mut out = lines.join("\n");
    if content.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Render `## Morning` into the note, below Notes and Focus. Rewritten only when it changes, which
/// in practice is when the briefing or a knowledge log lands after the note was created.
pub(super) fn refresh_morning(p: &Profile, note: &Path, today: NaiveDate) -> Result<()> {
    let today_s = today.format("%Y-%m-%d").to_string();
    let prev_note = latest_prev(&p.daily, &today_s)?.and_then(|f| fs::read_to_string(f).ok());
    let block = morning_section(p, prev_note.as_deref(), today);
    let content = fs::read_to_string(note)?;
    let stripped = remove_section(&content, "Morning");
    let stripped = set_title_line(&stripped, briefing_line(p, &today_s).as_deref());
    // Directly under Focus: the first `## ` heading after it (Projects, Refs), else the footer.
    let anchor = stripped.find("\n## Focus\n").and_then(|focus| {
        let after = focus + "\n## Focus\n".len();
        stripped[after..].find("\n## ").map(|i| after + i + 1)
    });
    let updated = match anchor {
        Some(i) => format!("{}{block}\n{}", &stripped[..i], &stripped[i..]),
        None => insert_before_footer(&stripped, &block),
    };
    if updated != content {
        md::write_atomic(note, &updated)?;
    }
    Ok(())
}

/// Rebuild today's refs index, point the note's `## Refs` at it, and re-render `## Morning`
/// (idempotent). The briefing writer calls this after it lands, so a note created before the
/// briefing stops saying "not written yet".
pub fn link_refs(p: &Profile, log: &Logger) -> Result<()> {
    link_refs_on(p, log, Local::now().date_naive())
}

pub(super) fn link_refs_on(p: &Profile, log: &Logger, day: NaiveDate) -> Result<()> {
    let note = p.daily.join(format!("{}.md", day.format("%Y-%m-%d")));
    if !note.exists() {
        return Ok(());
    }
    // Swallowed: a briefing or log that cannot be read must never abort the note.
    if let Err(e) = refresh_morning(p, &note, day) {
        log.warn("link-refs", &format!("morning section skipped: {e}"));
    }
    link_day_refs(p, log, day)
}

/// Rebuild `day`'s refs index (`report::rebuild_index`) and make that day's note's `## Refs`
/// the one link to it. The section carries the link once the day has a ref that `## Morning`
/// does not already render (anything but the briefing: Morning shows yesterday's day log, so
/// today's partial one is reached through the index). Lines the old per-file
/// linker wrote for that day are replaced by the link; anything else under `## Refs` is the
/// human's and stays.
pub(crate) fn link_day_refs(p: &Profile, log: &Logger, day: NaiveDate) -> Result<()> {
    let entries = crate::report::rebuild_index(p, day)?;
    let note = p.daily.join(format!("{}.md", day.format("%Y-%m-%d")));
    if !note.exists() {
        return Ok(());
    }
    let wanted = entries.iter().any(|e| e.stem != BRIEFING);
    let content = fs::read_to_string(&note)?;
    let index = wanted.then(|| crate::report::index_target(p, day));
    let updated = refs_section(&content, &p.refs_rel, day, index.as_deref());
    if updated != content {
        md::write_atomic(&note, &updated)?;
        log.info("link-refs", "linked the refs index");
    }
    Ok(())
}

/// `content` with its `## Refs` holding `- [[<index>]]` (when given) in place of the links an
/// older `link-refs` wrote for that day: a bare `- [[<refs_rel>/<day>/<stem>]]` each, or the
/// index link itself. A link with an alias, or to another day, is the human's and stays.
pub(super) fn refs_section(
    content: &str,
    refs_rel: &str,
    day: NaiveDate,
    index: Option<&str>,
) -> String {
    let prefix = format!("- [[{refs_rel}/{}/", day.format("%Y-%m-%d"));
    let archived = format!("- [[{refs_rel}/{}/", crate::report::ARCHIVE);
    let link = index.map(|t| format!("- [[{t}]]"));
    let generated = |l: &str| {
        let bare = |rest: &str| {
            rest.strip_suffix("]]")
                .is_some_and(|s| !s.contains(['|', '[', ']']))
        };
        let ours = l.strip_prefix(&prefix).is_some_and(bare);
        let old_index = l.starts_with(&archived)
            && l.ends_with(&format!(
                "/{}/{}]]",
                day.format("%Y-%m-%d"),
                crate::report::INDEX
            ));
        ours || old_index
    };
    let lines: Vec<&str> = content.lines().collect();
    let Some(span) = md::section_span(&lines, "Refs") else {
        let Some(link) = link else {
            return content.to_string();
        };
        // keep Refs above any trailing footer
        return insert_before_footer(content, &format!("\n## Refs\n{link}\n"));
    };
    let mut body: Vec<&str> = lines[span.clone()]
        .iter()
        .copied()
        .filter(|l| !generated(l.trim_end()))
        .collect();
    if let Some(link) = &link {
        body.insert(0, link.as_str());
    }
    let mut out: Vec<&str> = lines[..span.start].to_vec();
    out.extend(body);
    out.extend(&lines[span.end..]);
    let mut s = out.join("\n");
    if content.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// Add the backlog footer if not already present.
pub(super) fn ensure_footer(p: &Profile, note: &Path) -> Result<()> {
    let original = fs::read_to_string(note)?;
    // REGENERATE, don't skip-if-present. The footer is generated content like `## Watches`,
    // and its links change when the system does — a note written before the `Board:` link
    // existed would otherwise never gain it, so a new link would only ever reach notes
    // created after the upgrade and today's note would sit stale until tomorrow.
    //
    // Safe because the footer is always LAST: nothing legitimately writes below it (the
    // warning in focus::add is about a bug that would, not a feature that does), and every
    // section refresh goes through `insert_before_footer`.
    let mut content = original.clone();
    strip_backlog_footer(&mut content);
    // One link per line, so the footer reads as a menu you can move down with j/k and `gf`.
    // Every line carries its own `[[`, which is what `md::is_footer_rule` (and its Lua twin
    // in markdown.lua) keys on, so the footer is still found by its first line.
    let mut links: Vec<(String, String)> = Vec::new();
    // Config-driven (`footer_links`), so the list is edited in config.toml, not here.
    // Each link carries its own LABEL: a Backlog (no time trigger) and a Schedule (has one)
    // are different kinds of thing, and the old single "Backlogs:" heading said otherwise.
    for (label, b) in &p.footer_links {
        links.push((label.clone(), config::wikilink(&p.root, b)));
    }
    // Board first, then the index. The board is the one the human opens daily (it carries
    // the live list); the index is the slower "what projects exist" page. The agent board has
    // no line here: the board's own header links it, one click from this one.
    //
    // The board is linked against the VAULT, not this org's root: it is one cross-org file, so
    // an org-relative link would name a path inside that org that does not exist. That was the
    // live bug -- bnb's note read `Board: [[projects/board]]`, i.e. lab/bnb/projects/board.md,
    // which was never written. The editor puts both the org root and the vault on `path` (see
    // notes.nvim's gf setup), so the vault-relative form resolves from inside any org.
    if let Some(b) = crate::board::board_path(p) {
        links.push(("Board".into(), config::wikilink(&p.vault, &b)));
    }
    // The index, by contrast, IS this org's own -- so it stays org-relative, and gets a label
    // that says whose it is. Sitting unqualified beside the cross-org board, "Projects:" read
    // as the complete list while showing only one org's, which is how projects in another org
    // came to look missing.
    if let Some(pi) = &p.project_index {
        links.push((
            format!("{} projects", p.name),
            config::wikilink(&p.root, pi),
        ));
    }
    // The knowledge index (the `notes index --rebuild` MOC over knowledge/ + zettels), so the
    // curated side of the vault is one click from the day.
    links.push((
        "Knowledge".into(),
        config::wikilink(&p.root, &p.index.join("moc.md")),
    ));
    // The generated feeds, as links to their own pages.
    //
    // Unconditional and count-free, and both halves are load-bearing. This fragment used to
    // read `Inbox ({pending})`, which rewrote the note every time the count moved AND flipped
    // in and out of existence as it crossed zero - in the one line the status pages depend on
    // holding still. Rendering all three regardless of whether the page exists yet also keeps
    // the footer identical on every machine, so the note never becomes machine-dependent; an
    // unfollowed wikilink is normal in a vault. The inbox page is linked at the top of
    // `## Morning`, beside the outbox, instead.
    for f in status::Feed::ALL
        .into_iter()
        .filter(|f| *f != status::Feed::Inbox)
    {
        let t = config::wikilink(&p.root, &status::page_path(&p.root, f));
        if !t.is_empty() && !t.starts_with("..") && !t.starts_with('/') {
            links.push((f.title().to_string(), t));
        }
    }
    if !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str("\n---\n");
    for (label, target) in &links {
        content.push_str(&format!("- {label}: [[{target}]]\n"));
    }
    // Only write on change: `notes today` is idempotent and runs on every shell init, so a
    // no-op rewrite would churn the vault's mtime and its git sync every single time.
    if content != original {
        md::write_atomic(note, &content)?;
    }
    Ok(())
}

/// Byte offset of the note's link footer — the LAST `\n---\n` whose next line carries a
/// wikilink.
///
/// It used to be a literal search for `\n---\nBacklogs:`, which stopped working the moment
/// the footer's labels became config-driven (`Backlog: … · Schedule: …`). Matching on any
/// one label is no better, since a custom `footer_links` entry is labelled by its filename.
///
/// The `[[` test is what distinguishes the footer from the OTHER horizontal rule in a note:
/// `focus_sweep` writes `---` immediately above `### Done`, and that line has no wikilink.
/// Taking the LAST match keeps the footer's own identity even if a body line ever matched.
/// Old `Backlogs:` footers still resolve, so a pre-migration note migrates in place.
pub(super) fn footer_idx(content: &str) -> Option<usize> {
    const RULE: &str = "\n---\n";
    let mut found = None;
    let mut from = 0;
    while let Some(rel) = content[from..].find(RULE) {
        let at = from + rel;
        let line_start = at + RULE.len();
        let line_end = content[line_start..]
            .find('\n')
            .map(|n| line_start + n)
            .unwrap_or(content.len());
        if content[line_start..line_end].contains("[[") {
            found = Some(at);
        }
        from = at + RULE.len();
    }
    found
}

/// Truncate a note at its link footer, leaving the body. Carry-forward reads the previous
/// note's sections, and the last H2 sits directly above the footer with no H2 between — so
/// stripping it here keeps the footer out of the carried section (and thus out of
/// tomorrow's note).
pub(crate) fn strip_backlog_footer(content: &mut String) {
    if let Some(idx) = footer_idx(content) {
        content.truncate(idx);
    }
}

pub(crate) fn insert_before_footer(content: &str, block: &str) -> String {
    if let Some(idx) = footer_idx(content) {
        let (head, tail) = content.split_at(idx);
        format!(
            "{}\n\n{}{}",
            head.trim_end(),
            block.trim_start_matches('\n'),
            tail
        )
    } else {
        format!(
            "{}\n\n{}",
            content.trim_end(),
            block.trim_start_matches('\n')
        )
    }
}

/// Remove a `## heading` section (its heading line + body up to the next `## ` heading,
/// the `---` footer rule, or EOF). Returns the content unchanged when the heading is
/// absent. Used to re-render the `## Watches` section in place each run.
pub(crate) fn remove_section(content: &str, heading: &str) -> String {
    let target = format!("## {heading}");
    let lines: Vec<&str> = content.lines().collect();
    let Some(start) = lines.iter().position(|l| l.trim() == target) else {
        return content.to_string();
    };
    let mut end = lines.len();
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        if l.trim_start().starts_with("## ") || l.trim() == "---" {
            end = i;
            break;
        }
    }
    let mut kept: Vec<&str> = Vec::new();
    kept.extend_from_slice(&lines[..start]);
    kept.extend_from_slice(&lines[end..]);
    let mut out = kept.join("\n");
    if content.ends_with('\n') && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}
