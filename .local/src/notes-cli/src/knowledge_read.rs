//! `notes knowledge list|search|show`: the read side of the compiled pages, behind
//! `kblab knowledge`, the one door an agent uses.
//!
//! A page is named by its path under `knowledge/` with no `.md` (`core/ops/ci`); `list` and
//! `search` print that name and `show` takes it. No read prints much more than [`PAGE_MAX`]
//! bytes: a longer page (or section) answers with its headings and their sizes, so the next call
//! asks for one of them, and text with no smaller heading is cut with a line that says so.
//! Nothing here writes: `notes knowledge apply` is the pages' one writer.

use crate::config::Profile;
use crate::find;
use crate::headings::{headings, Heading};
use crate::knowledge_registry::{self, Domain, Registry};
use crate::md;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

/// The most of a page one read prints, in bytes. A page over it is too big to read whole.
// limit(size): a read's text stays in the caller's context; the rest is one --section away
pub const PAGE_MAX: usize = 16 * 1024;
/// How many near pages an unknown name is answered with.
const NEAR: usize = 5; // mechanism: an error message's length, no operator choice

/// The read verbs of `notes knowledge`.
#[derive(clap::Subcommand)]
pub enum Cmd {
    /// The domains with their page counts, or one domain's pages: name, size, summary
    List {
        /// A domain's id, last segment or alias (`core/ops`, `ops`)
        domain: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Ranked lookup over the compiled pages alone (`notes find` searches the whole vault):
    /// `name<TAB>line<TAB>score<TAB>title<TAB>snippet`, best first
    Search {
        /// The query, in `notes find`'s syntax; `--` goes before a `-word`
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        /// Most pages to print
        #[arg(short = 'n', long, default_value_t = 5)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// Print a page, or for one over 16 KB its headings, to ask for one with --section
    Show {
        /// A page as `list` and `search` name it (`core/ops/ci`), a `[[link]]` or a path
        page: String,
        /// Only this section, by its heading, a part of it, or its line (`L45`)
        #[arg(long)]
        section: Option<String>,
        /// Only the lines that hold the most of these words
        #[arg(long = "match", value_name = "WORDS")]
        words: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

pub fn run(p: &Profile, cmd: Cmd) -> Result<i32> {
    match cmd {
        Cmd::List { domain, json } => list(p, domain.as_deref(), json)?,
        Cmd::Search { query, limit, json } => search(p, &query.join(" "), limit, json)?,
        Cmd::Show {
            page,
            section,
            words,
            json,
        } => show(p, &page, section.as_deref(), words.as_deref(), json)?,
    }
    Ok(0)
}

struct Page {
    name: String,
    path: PathBuf,
}

/// Every page, by name. The files directly in `knowledge/` (the README, the schema) are about the
/// base, not pages of it.
fn pages(p: &Profile) -> Vec<Page> {
    find::files(std::slice::from_ref(&p.knowledge), &p.knowledge)
        .into_iter()
        .filter_map(|path| {
            let name = page_name(p, &path)?;
            Some(Page { name, path })
        })
        .collect()
}

/// `core/ops/ci` for `<knowledge>/core/ops/ci.md`; None for a file that is not a page.
fn page_name(p: &Profile, path: &std::path::Path) -> Option<String> {
    let rel = path.strip_prefix(&p.knowledge).ok()?.with_extension("");
    let name = rel.to_str()?;
    name.contains('/').then(|| name.to_string())
}

/// What `list` and `show` say about a page: its title, summary and update day.
struct Meta {
    title: String,
    summary: String,
    updated: String,
}

fn meta(name: &str, front: &str) -> Meta {
    let get = |k: &str| md::parse_yaml_scalar(front, k).unwrap_or_default();
    let title = Some(get("title")).filter(|t| !t.is_empty());
    Meta {
        title: title.unwrap_or_else(|| name.to_string()),
        summary: get("summary"),
        updated: get("updated"),
    }
}

fn kb(bytes: usize) -> String {
    format!("{:.1} KB", bytes as f64 / 1024.0)
}

/// `list`: the domains with their page counts, or one domain's pages.
fn list(p: &Profile, domain: Option<&str>, as_json: bool) -> Result<()> {
    let Some(reg) = knowledge_registry::load(p)? else {
        bail!(
            "no domain registry: {}",
            knowledge_registry::path(p).display()
        );
    };
    let all = pages(p);
    let Some(want) = domain else {
        return list_domains(p, &reg, &all, as_json);
    };
    let d = named_domain(&reg, want)?;
    let mut rows = Vec::new();
    for page in &all {
        if reg
            .find(&p.knowledge, &page.path)
            .is_some_and(|x| x.id == d.id)
        {
            let text = read(page)?;
            let (front, body) = find::front_matter(&text);
            rows.push((page, meta(&page.name, front), body.len()));
        }
    }
    if as_json {
        let rows: Vec<Value> = rows
            .iter()
            .map(|(page, m, bytes)| {
                json!({"name": page.name, "path": page.path, "title": m.title,
                       "summary": m.summary, "updated": m.updated, "bytes": bytes})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    for (page, m, bytes) in rows {
        let about = if m.summary.is_empty() {
            m.title
        } else {
            m.summary
        };
        println!("{}\t{}\t{about}", page.name, kb(bytes));
    }
    Ok(())
}

fn list_domains(p: &Profile, reg: &Registry, all: &[Page], as_json: bool) -> Result<()> {
    let count = |d: &Domain| {
        all.iter()
            .filter(|x| {
                reg.find(&p.knowledge, &x.path)
                    .is_some_and(|f| f.id == d.id)
            })
            .count()
    };
    if as_json {
        let rows: Vec<Value> = reg
            .domain
            .iter()
            .map(|d| json!({"id": d.id, "pages": count(d), "is": d.is.trim()}))
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    for d in &reg.domain {
        println!("{}\t{}\t{}", d.id, count(d), d.is.trim());
    }
    Ok(())
}

/// The domain an id, its last segment or an alias names (all three are unique in the registry).
fn named_domain<'a>(reg: &'a Registry, want: &str) -> Result<&'a Domain> {
    let want = want.trim_matches('/');
    let hit = reg
        .domain
        .iter()
        .find(|d| d.id == want || d.leaf() == want || d.aliases.iter().any(|a| a == want));
    hit.with_context(|| {
        let ids: Vec<&str> = reg.domain.iter().map(|d| d.id.as_str()).collect();
        format!("no domain '{want}'; the domains are: {}", ids.join(" "))
    })
}

fn read(page: &Page) -> Result<String> {
    fs::read_to_string(&page.path).with_context(|| format!("reading {}", page.path.display()))
}

/// The pages that answer `query`, best first, by `notes find`'s ranking over `knowledge/` alone.
fn hits(p: &Profile, query: &str, limit: usize) -> Result<Vec<(String, find::Hit)>> {
    // The base's own files rank too, so take every hit and cut after they are out.
    let found = find::search_in(p, std::slice::from_ref(&p.knowledge), query, usize::MAX)?;
    Ok(found
        .into_iter()
        .filter_map(|h| Some((page_name(p, &h.path)?, h)))
        .take(limit)
        .collect())
}

/// `search`: `name<TAB>line<TAB>score<TAB>title<TAB>snippet`, or JSON.
fn search(p: &Profile, query: &str, limit: usize, as_json: bool) -> Result<()> {
    let found = hits(p, query, limit)?;
    if as_json {
        let rows: Vec<Value> = found
            .iter()
            .map(|(name, h)| {
                json!({"name": name, "path": h.path, "line": h.line, "score": h.score,
                       "coverage": h.coverage, "title": h.title, "snippet": h.snippet})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    if found.is_empty() {
        eprintln!("no knowledge page matches '{query}'");
    }
    for (name, h) in found {
        let title = h.title.replace('\t', " ");
        println!("{name}\t{}\t{}\t{title}\t{}", h.line, h.score, h.snippet);
    }
    Ok(())
}

/// The page `target` names: a name, a domain (its index page), a `[[knowledge/...]]` link, a full
/// path, or the end of one page's name. Only a listed page is ever read.
fn resolve(p: &Profile, target: &str) -> Result<Page> {
    let t = target
        .trim()
        .trim_start_matches("[[")
        .trim_end_matches("]]");
    let t = t.split(['|', '#']).next().unwrap_or("").trim();
    let root = p.knowledge.to_string_lossy();
    let t = t.strip_prefix(root.as_ref()).unwrap_or(t).trim_matches('/');
    let t = t.strip_prefix("knowledge/").unwrap_or(t);
    let t = t.strip_suffix(".md").unwrap_or(t);
    let mut all = pages(p);
    let index = format!("{t}/{}", knowledge_registry::INDEX.trim_end_matches(".md"));
    for want in [t, index.as_str()] {
        if let Some(i) = all.iter().position(|x| x.name == want) {
            return Ok(all.swap_remove(i));
        }
    }
    let tail = format!("/{t}");
    let ends: Vec<usize> = (0..all.len())
        .filter(|&i| all[i].name.ends_with(&tail))
        .collect();
    if let [one] = ends[..] {
        return Ok(all.swap_remove(one));
    }
    let near: Vec<String> = if ends.is_empty() {
        let words = t.replace(['/', '-'], " ");
        hits(p, &words, NEAR)?.into_iter().map(|(n, _)| n).collect()
    } else {
        ends.iter().map(|&i| all[i].name.clone()).collect()
    };
    if near.is_empty() {
        bail!("no page '{t}'; `kblab knowledge list` names the domains");
    }
    bail!("no page '{t}'; the closest: {}", near.join(" "))
}

/// A heading and the text it owns: up to the next heading at its level or above.
struct Section<'a> {
    head: &'a Heading,
    end: usize,
}

fn spans(heads: &[Heading], len: usize) -> Vec<Section<'_>> {
    heads
        .iter()
        .enumerate()
        .map(|(i, head)| Section {
            head,
            end: heads[i + 1..]
                .iter()
                .find(|h| h.level <= head.level)
                .map_or(len, |h| h.at),
        })
        .collect()
}

/// The section `want` names: its whole heading, else its line (`L45`, for a heading a page repeats),
/// else the one heading that holds it.
fn pick<'a, 'b>(all: &'b [Section<'a>], want: &str, page: &str) -> Result<&'b Section<'a>> {
    let want = want.trim_start_matches('#').trim().to_lowercase();
    let by = |f: &dyn Fn(&Section) -> bool| all.iter().filter(|s| f(s)).collect::<Vec<_>>();
    let mut held = by(&|s| s.head.text.to_lowercase() == want);
    if held.is_empty() {
        held = by(&|s| format!("l{}", s.head.line + 1) == want);
    }
    if held.is_empty() {
        held = by(&|s| s.head.text.to_lowercase().contains(&want));
    }
    match held[..] {
        [one] => Ok(one),
        [] => bail!(
            "no section '{want}' in {page}; its sections: {}",
            titles(all.iter())
        ),
        _ => bail!(
            "'{want}' names several sections of {page}, so ask by line: {}",
            titles(held.into_iter())
        ),
    }
}

fn titles<'a, 'b: 'a>(s: impl Iterator<Item = &'a Section<'b>>) -> String {
    s.map(|s| format!("\"{}\" (L{})", s.head.text, s.head.line + 1))
        .collect::<Vec<_>>()
        .join(", ")
}

/// `text` whole, or its first [`PAGE_MAX`] bytes, cut at a line's end where there is one.
fn cut(text: &str) -> &str {
    if text.len() <= PAGE_MAX {
        return text;
    }
    let mut at = PAGE_MAX;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let head = &text[..at];
    head.rfind('\n').map_or(head, |n| &head[..=n])
}

/// The lines of `text` that hold the most of `words`, each `L<line>: <text>` under its heading.
/// `first` is the file line `text` starts on, less one.
fn matching(text: &str, words: &str, first: usize) -> String {
    let want: HashSet<String> = find::content_words(find::tokenize(words))
        .into_iter()
        .collect();
    let score = |l: &str| {
        let got: HashSet<String> = find::tokenize(l).into_iter().collect();
        want.intersection(&got).count()
    };
    let lines: Vec<(usize, &str, usize)> = text
        .lines()
        .enumerate()
        .map(|(i, l)| (first + i + 1, l, score(l)))
        .collect();
    let best = lines.iter().map(|l| l.2).max().unwrap_or(0);
    let heads = headings(text, 0);
    let mut out = String::new();
    let mut under = None;
    for (line, l, _) in lines.iter().filter(|l| best > 0 && l.2 == best) {
        let head = heads.iter().rev().find(|h| first + h.line < *line);
        if head.map(|h| h.at) != under {
            under = head.map(|h| h.at);
            if let Some(h) = head.filter(|h| first + h.line + 1 != *line) {
                out.push_str(&format!("{} {}\n", "#".repeat(h.level), h.text));
            }
        }
        out.push_str(&format!("L{line}: {l}\n"));
    }
    out
}

/// What one `show` prints of a page.
struct View {
    text: String,
    /// The bytes the ask covers, of which `text` may be a part.
    bytes: usize,
    whole: bool,
    /// The bytes before the first of `sections` that did not fit in `text`.
    left: usize,
    /// Heading, level, file line and size of each section to ask for next.
    sections: Vec<(String, usize, usize, usize)>,
}

fn view(content: &str, page: &str, section: Option<&str>, words: Option<&str>) -> Result<View> {
    let body_at = content.len() - find::front_matter(content).1.len();
    let heads = headings(content, body_at);
    let mut all = spans(&heads, content.len());
    // The first `# ` is the page's title; a later one is a part of the page like any heading.
    if heads.first().is_some_and(|h| h.level == 1) {
        all.remove(0);
    }
    let picked = section.map(|s| pick(&all, s, page)).transpose()?;
    let (from, to, level) = picked.map_or((body_at, content.len(), 0), |s| {
        (s.head.at, s.end, s.head.level)
    });
    let text = &content[from..to];
    if let Some(words) = words {
        let found = matching(text, words, content[..from].matches('\n').count());
        if found.is_empty() {
            bail!("no line of {page} has any of '{words}'");
        }
        let text = cut(&found).to_string();
        let left = found.len() - text.len();
        return Ok(View {
            text,
            bytes: found.len(),
            whole: left == 0,
            left,
            sections: Vec::new(),
        });
    }
    let bytes = text.len();
    if bytes <= PAGE_MAX {
        return Ok(View {
            text: text.to_string(),
            bytes,
            whole: true,
            left: 0,
            sections: Vec::new(),
        });
    }
    let inner: Vec<&Section> = all
        .iter()
        .filter(|s| s.head.at >= from && s.end <= to && s.head.level > level)
        .collect();
    // The text before the first heading below is the ask's own; it is often the point of it.
    let own = inner.first().map_or(text, |s| &content[from..s.head.at]);
    let text = cut(own).to_string();
    Ok(View {
        left: own.len() - text.len(),
        text,
        bytes,
        whole: false,
        sections: inner
            .iter()
            .map(|s| {
                (
                    s.head.text.clone(),
                    s.head.level,
                    s.head.line + 1,
                    s.end - s.head.at,
                )
            })
            .collect(),
    })
}

/// `show`: a page, one section of it, or the lines of either that match.
fn show(
    p: &Profile,
    target: &str,
    section: Option<&str>,
    words: Option<&str>,
    as_json: bool,
) -> Result<()> {
    let page = resolve(p, target)?;
    let content = read(&page)?;
    let m = meta(&page.name, find::front_matter(&content).0);
    let v = view(&content, &page.name, section, words)?;
    if as_json {
        let sections: Vec<Value> = v
            .sections
            .iter()
            .map(|(h, level, line, bytes)| {
                json!({"heading": h, "level": level, "line": line, "bytes": bytes})
            })
            .collect();
        let out = json!({"name": page.name, "path": page.path, "title": m.title,
            "summary": m.summary, "updated": m.updated, "bytes": v.bytes, "whole": v.whole,
            "left": v.left, "text": v.text, "sections": sections});
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    println!("{}", v.text.trim_end());
    if v.whole {
        return Ok(());
    }
    print!("{}", rest(&v, &page));
    Ok(())
}

/// What a read that is not whole says after its text: how much was cut, and the parts to ask for.
fn rest(v: &View, page: &Page) -> String {
    let mut out = String::new();
    if v.left > 0 {
        out.push_str(&format!(
            "\n[cut: {} of {} shown. Narrow it with --match \"<words>\", or read {}]\n",
            kb(v.text.len()),
            kb(v.text.len() + v.left),
            page.path.display()
        ));
    }
    if v.sections.is_empty() {
        return out;
    }
    out.push_str(&format!(
        "\n[{}, too long to print whole. Ask for one part: kblab knowledge show {} \
         --section \"<heading>\" (or its L number), or --match \"<words>\"]\n",
        kb(v.bytes),
        page.name
    ));
    let top = v.sections.iter().map(|s| s.1).min().unwrap_or(0);
    for (h, level, line, bytes) in &v.sections {
        let indent = "  ".repeat(level - top);
        out.push_str(&format!("{indent}{h}\tL{line}\t{}\n", kb(*bytes)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(n: usize) -> String {
        "filler text of a page\n".repeat(n)
    }

    #[test]
    fn a_short_page_prints_whole_without_its_front_matter() {
        let v = view("---\ntitle: T\n---\n\n# T\n\nhello\n", "a/b", None, None).unwrap();
        assert!(v.whole);
        assert_eq!(v.text.trim(), "# T\n\nhello");
    }

    #[test]
    fn a_long_page_answers_with_its_headings_and_a_section_with_its_own() {
        let big = long(500);
        let page = format!("# T\n\nintro\n\n## One\n\n{big}\n### Deep\n\n{big}\n## Two\n\nshort\n");
        let v = view(&page, "a/b", None, None).unwrap();
        assert!(!v.whole);
        assert_eq!(v.text.trim(), "# T\n\nintro");
        let heads: Vec<&str> = v.sections.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(heads, ["One", "Deep", "Two"]);

        let one = view(&page, "a/b", Some("one"), None).unwrap();
        assert!(!one.whole, "One holds Deep, so it is over the limit too");
        assert_eq!(one.sections.len(), 1);
        assert_eq!(one.sections[0].0, "Deep");
        let two = view(&page, "a/b", Some("## Two"), None).unwrap();
        assert!(two.whole);
        assert_eq!(two.text.trim(), "## Two\n\nshort");
    }

    #[test]
    fn text_with_no_smaller_heading_is_cut_and_says_so() {
        let v = view(&format!("# T\n\n{}", long(2000)), "a/b", None, None).unwrap();
        assert!(!v.whole && v.sections.is_empty());
        assert!(v.text.len() <= PAGE_MAX && v.text.ends_with('\n'));
        assert!(v.bytes > PAGE_MAX);
        let wide = "\u{e9}".repeat(PAGE_MAX);
        assert!(
            cut(&wide).len() <= PAGE_MAX,
            "a line with no end is cut inside it"
        );
    }

    #[test]
    fn an_unclear_section_names_the_choices() {
        let page = "# T\n\n## Red runs\n\na\n\n## Green runs\n\nb\n";
        let err = |s| view(page, "a/b", Some(s), None).err().unwrap().to_string();
        assert!(
            err("runs").contains("\"Red runs\" (L3), \"Green runs\" (L7)"),
            "{}",
            err("runs")
        );
        assert!(err("blue").contains("no section 'blue'"), "{}", err("blue"));
        assert!(view(page, "a/b", Some("red"), None).is_ok());
    }

    #[test]
    fn a_match_prints_the_lines_with_the_most_words_under_their_heading() {
        let page = "---\ntitle: T\n---\n# T\n\n## Gates\n\nthe merge gate\nthe merge gate budget\n\n## Other\n\nbudget\n";
        let v = view(page, "a/b", None, Some("gate budget")).unwrap();
        assert_eq!(v.text, "## Gates\nL9: the merge gate budget\n");
        let v = view(page, "a/b", Some("Other"), Some("budget")).unwrap();
        assert_eq!(v.text, "## Other\nL13: budget\n");
        assert!(view(page, "a/b", None, Some("zebra")).is_err());
    }

    #[test]
    fn a_match_counts_no_stopwords() {
        let page = "# T\n\nhow to add the key\nreap worktrees\n";
        let v = view(page, "a/b", None, Some("how to reap the worktree")).unwrap();
        assert_eq!(v.text, "# T\nL4: reap worktrees\n");
    }

    #[test]
    fn a_heading_the_page_repeats_is_asked_for_by_its_line() {
        let page = "# T\n\n## A\n\n### Why\n\none\n\n## B\n\n### Why\n\ntwo\n";
        let err = view(page, "a/b", Some("Why"), None).err().unwrap();
        assert!(
            err.to_string().contains("\"Why\" (L5), \"Why\" (L11)"),
            "{err}"
        );
        let v = view(page, "a/b", Some("L11"), None).unwrap();
        assert_eq!(v.text, "### Why\n\ntwo\n");
    }

    #[test]
    fn a_long_intro_before_a_heading_says_how_much_was_cut() {
        let page = format!("# T\n\n## A\n\n{}\n### Detail\n\nend\n", long(1000));
        let v = view(&page, "a/b", Some("A"), None).unwrap();
        assert!(v.left > 0 && v.sections.len() == 1);
        let at = Page {
            name: "a/b".into(),
            path: "/v/a/b.md".into(),
        };
        let said = rest(&v, &at);
        assert!(said.contains("[cut: 16.0 KB of 21.5 KB shown"), "{said}");
        assert!(said.contains("Detail\tL"), "{said}");
    }

    #[test]
    fn a_later_top_heading_ends_a_section_and_is_one() {
        let page = "# T\n\n## A\n\none\n\n# Part 2\n\ntwo\n\n## B\n\nthree\n";
        let v = view(page, "a/b", Some("A"), None).unwrap();
        assert_eq!(v.text, "## A\n\none\n\n");
        let v = view(page, "a/b", Some("Part 2"), None).unwrap();
        assert!(v.text.contains("two") && v.text.contains("three"));
        let big = format!("{page}{}", long(1000));
        let v = view(&big, "a/b", None, None).unwrap();
        let heads: Vec<&str> = v.sections.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(heads, ["A", "Part 2", "B"]);
    }
}
