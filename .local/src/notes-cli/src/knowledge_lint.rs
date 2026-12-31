//! `notes knowledge lint`: how far the knowledge base has drifted from its schema and registry.
//!
//! Deterministic, and read-only but for one write: a `.repos` link this machine's export predates
//! re-exports its repo the way a sheet render does (`agent_sheet::refresh_export`). It counts the same rules `apply` enforces on a write, run over
//! every page already there, plus what only shows across pages (near-duplicate titles, broken
//! links). Given the retired list (`--retired`, see `knowledge_retired.rs`), it also counts the
//! lines that still name a retired host or command as live. A cleanup pass reads the `--json`
//! counts; zero in every class is the goal. A canonical doc links back to its hub page with a
//! `kblab knowledge show <page>` line; one that opens no page (a page renamed or split) is
//! `hub_link_broken`. A page over `knowledge_read::PAGE_MAX` is `oversize`: `show` would cut it, so
//! `notes knowledge due` hands it to the engine's curate pass first, to split by topic.

use crate::config::{self, Profile};
use crate::index;
use crate::knowledge::{
    articles, core_topics, dated, frontmatter, kind_violation, list_tags, normalize, tag_vocab,
    title_of, REQUIRED,
};
use crate::knowledge_read::PAGE_MAX;
use crate::knowledge_registry::{self as registry, Registry};
use crate::knowledge_retired::{self as retired, List};
use agent_core::paths::expand_home;
use anyhow::Result;
use std::collections::{BTreeSet, HashSet};
use std::fs;

/// Two titles whose words overlap by at least this share are near-duplicates.
const NEAR_DUP_PCT: usize = 75;

/// The classes in the order they print, so the output and the JSON keys never reorder.
const CLASSES: [&str; 13] = [
    "unregistered",
    "dated_slug",
    "no_frontmatter",
    "unknown_tag",
    "near_duplicate_title",
    "broken_link",
    "oversize",
    "core_no_canonical",
    "project_restates_core",
    "repo_doc_unrouted",
    "hub_link_broken",
    "retired_host",
    "retired_command",
];

pub struct Report {
    pub articles: usize,
    /// one entry per class in `CLASSES` order: (class, one line per finding)
    pub classes: Vec<(&'static str, Vec<String>)>,
}

impl Report {
    pub fn total(&self) -> usize {
        self.classes.iter().map(|(_, v)| v.len()).sum()
    }

    fn class(&mut self, name: &str) -> &mut Vec<String> {
        &mut self
            .classes
            .iter_mut()
            .find(|(c, _)| *c == name)
            .expect("a class in CLASSES")
            .1
    }
}

/// The title's words that say what it is about: lowercase, 3 letters or more, no bare numbers
/// (a date in a title splits into numbers, so dated diaries of one topic compare equal).
fn title_words(title: &str) -> BTreeSet<String> {
    normalize(title)
        .split(' ')
        .filter(|w| w.len() >= 3 && !w.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect()
}

/// The classes one page's file shows on its own: a domain it is in (no registry means nothing is
/// registered yet, so every page counts), a dated slug, and its size against what `show` prints.
fn file_classes(
    f: &std::path::Path,
    rel: &str,
    content: &str,
    unregistered: bool,
) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    if unregistered {
        out.push(("unregistered", rel.to_string()));
    }
    if dated(&f.file_stem().unwrap_or_default().to_string_lossy()) {
        out.push(("dated_slug", rel.to_string()));
    }
    if content.len() > PAGE_MAX {
        let why = format!("{rel}: {} bytes, over {PAGE_MAX}", content.len());
        out.push(("oversize", why));
    }
    out
}

pub fn lint(p: &Profile, gone: &List) -> Result<Report> {
    let reg: Option<Registry> = registry::load(p)?;
    let vocab = tag_vocab(reg.as_ref());
    let core = reg.as_ref().map(|r| core_topics(p, r)).unwrap_or_default();
    let mut report = Report {
        articles: 0,
        classes: CLASSES.iter().map(|c| (*c, Vec::new())).collect(),
    };
    let mut titles: Vec<(String, BTreeSet<String>)> = Vec::new();

    for f in articles(p) {
        report.articles += 1;
        let rel = format!("{}.md", config::wikilink(&p.root, &f));
        let content = fs::read_to_string(&f).unwrap_or_default();
        let domain = reg.as_ref().and_then(|r| r.find(&p.knowledge, &f));
        for (class, line) in file_classes(&f, &rel, &content, domain.is_none()) {
            report.class(class).push(line);
        }
        frontmatter_findings(&rel, &content, &vocab, &mut report);
        let title = title_of(&f, &content);
        if let Some(d) = domain {
            kind_finding(&rel, &title, &content, d, &core, &mut report);
        }
        retired_findings(&rel, &content, gone, &mut report);
        titles.push((rel, title_words(&title)));
    }

    doc_classes(p, reg.as_ref(), &mut report);
    near_duplicates(&titles, &mut report);

    let broken = broken_links(p, project_map::cached().as_deref())?;
    report.class("broken_link").extend(broken);
    Ok(report)
}

/// Files a page's missing required frontmatter keys and tags outside the vocabulary.
fn frontmatter_findings(rel: &str, content: &str, vocab: &HashSet<String>, report: &mut Report) {
    let fm = frontmatter(content);
    let missing: Vec<&str> = match &fm {
        None => vec!["frontmatter"],
        Some(fm) => REQUIRED
            .iter()
            .copied()
            .filter(|k| fm.get(*k).is_none_or(|v| v.is_empty() || v == "[]"))
            .collect(),
    };
    if !missing.is_empty() {
        report
            .class("no_frontmatter")
            .push(format!("{rel}: missing {}", missing.join(", ")));
    }
    if let Some(tags) = fm.as_ref().and_then(|fm| fm.get("tags")) {
        for t in list_tags(tags).into_iter().filter(|t| !vocab.contains(t)) {
            report.class("unknown_tag").push(format!("{rel}: `{t}`"));
        }
    }
}

/// Files a page that breaks its domain's kind rule.
fn kind_finding(
    rel: &str,
    title: &str,
    content: &str,
    d: &registry::Domain,
    core: &HashSet<String>,
    report: &mut Report,
) {
    if let Some(why) = kind_violation(d, title, content, core) {
        let class = if d.kind() == registry::Kind::Core {
            "core_no_canonical"
        } else {
            "project_restates_core"
        };
        report.class(class).push(format!("{rel}: {why}"));
    }
}

/// Files each retired host or command a page still names.
fn retired_findings(rel: &str, content: &str, gone: &List, report: &mut Report) {
    for h in gone.stale(content) {
        let class = match h.retired.kind {
            retired::Kind::Host => "retired_host",
            retired::Kind::Command => "retired_command",
        };
        report.class(class).push(format!(
            "{rel}:{}: `{}` {}",
            h.line, h.retired.name, h.retired.why
        ));
    }
}

/// Files each pair of page titles that share enough words to read as one topic.
fn near_duplicates(titles: &[(String, BTreeSet<String>)], report: &mut Report) {
    for (i, (a, wa)) in titles.iter().enumerate() {
        for (b, wb) in &titles[i + 1..] {
            if wa.len() < 2 || wb.len() < 2 {
                continue;
            }
            let shared = wa.intersection(wb).count();
            let union = wa.union(wb).count();
            if shared * 100 >= union * NEAR_DUP_PCT {
                report
                    .class("near_duplicate_title")
                    .push(format!("{a} ~ {b}"));
            }
        }
    }
}

/// The words of `text` trimmed of the quoting and punctuation around a path or page name.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| "`'\"()[],;:.".contains(c)))
}

/// The docs a page's `Canonical:` lines name by path: `~/...md` or `/...md`.
fn canonical_docs(content: &str) -> Vec<String> {
    (content.lines())
        .filter(|l| l.starts_with("Canonical:"))
        .flat_map(words)
        .filter(|w| (w.starts_with("~/") || w.starts_with('/')) && w.ends_with(".md"))
        .map(str::to_string)
        .collect()
}

/// The pages a doc's `kblab knowledge show <page>` commands name.
fn hub_links(text: &str) -> Vec<&str> {
    (text.match_indices("kblab knowledge show "))
        .filter_map(|(i, m)| words(&text[i + m.len()..]).next())
        .filter(|w| !w.is_empty() && !w.starts_with(['-', '<']))
        .collect()
}

/// The classes found in docs rather than pages: an exported repo doc no domain routes, and a
/// canonical doc's hub link that opens no page.
fn doc_classes(p: &Profile, reg: Option<&Registry>, report: &mut Report) {
    if let Some(r) = reg {
        for doc in crate::knowledge_hubs::unrouted(p, r) {
            report.class("repo_doc_unrouted").push(format!(
                "{}/{doc}: no domain routes it",
                crate::agent_sheet::EXPORT_DIR
            ));
        }
    }
    let hubs = broken_hub_links(p, reg);
    report.class("hub_link_broken").extend(hubs);
}

/// The canonical docs' `kblab knowledge show <page>` lines that open no page, one
/// `<doc>: ... opens no page` each. The docs are the registry's and those each page's `Canonical:`
/// lines name.
fn broken_hub_links(p: &Profile, reg: Option<&Registry>) -> Vec<String> {
    let mut docs: BTreeSet<String> = (reg.iter().flat_map(|r| &r.domain))
        .flat_map(|d| d.canonical.iter().cloned())
        .collect();
    for f in articles(p) {
        docs.extend(canonical_docs(&fs::read_to_string(&f).unwrap_or_default()));
    }
    let mut out = Vec::new();
    for doc in &docs {
        let text = fs::read_to_string(expand_home(doc)).unwrap_or_default();
        for page in hub_links(&text) {
            if !p.knowledge.join(format!("{page}.md")).is_file() {
                out.push(format!(
                    "{doc}: `kblab knowledge show {page}` opens no page"
                ));
            }
        }
    }
    out
}

/// The links from a knowledge page that open nothing, one `<page>.md -> [[<target>]]` each.
/// Project map `map` places a `.repos/<checkout>` link's clone, so a doc its origin has that this
/// machine's export predates is re-exported and never counts ([`crate::agent_sheet::refresh_export`]).
fn broken_links(p: &Profile, map: Option<&project_map::Registry>) -> Result<Vec<String>> {
    // The index scan resolves links between scanned notes; a target it cannot place may still be
    // a real file (a journal note, a `_log`), which is not broken, and a `.repos` link may name a
    // doc the clone's origin has that this machine's export predates (the hub synced from a machine
    // that fetched later), which is not broken either.
    // SCHEMA.md is the contract, not an article: its example links name pages no vault must have.
    let schema = p.knowledge.join(crate::knowledge::SCHEMA_FILE);
    let scan = index::scan(p)?;
    let mut out = Vec::new();
    let knowledge_links: BTreeSet<&str> = scan
        .notes
        .iter()
        .filter(|n| n.kind == index::Kind::Knowledge)
        .map(|n| n.link.as_str())
        .collect();
    for (src, target) in &scan.dead {
        if !knowledge_links.contains(src.as_str()) || p.root.join(format!("{src}.md")) == schema {
            continue;
        }
        let on_disk = [p.root.join(format!("{target}.md")), p.root.join(target)]
            .iter()
            .any(|f| f.is_file());
        if !on_disk && !map.is_some_and(|m| crate::agent_sheet::refresh_export(m, &p.vault, target))
        {
            out.push(format!("{src}.md -> [[{target}]]"));
        }
    }
    Ok(out)
}

pub fn run(p: &Profile, json: bool, gone: &List) -> Result<()> {
    let r = lint(p, gone)?;
    if json {
        let classes: serde_json::Map<String, serde_json::Value> = r
            .classes
            .iter()
            .map(|(c, items)| {
                (
                    c.to_string(),
                    serde_json::json!({ "count": items.len(), "items": items }),
                )
            })
            .collect();
        let out = serde_json::json!({
            "articles": r.articles,
            "total": r.total(),
            "classes": classes,
        });
        println!("{}", serde_json::to_string_pretty(&out)?);
        return Ok(());
    }
    println!(
        "knowledge lint: {} finding(s) across {} article(s)",
        r.total(),
        r.articles
    );
    for (c, items) in &r.classes {
        println!("  {c:<22} {}", items.len());
    }
    for (c, items) in r.classes.iter().filter(|(_, v)| !v.is_empty()) {
        println!("\n{c}:");
        for i in items {
            println!("  {i}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn vault(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notes-klint-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("knowledge")).unwrap();
        dir
    }

    fn write(root: &Path, rel: &str, body: &str) {
        let f = root.join(rel);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, body).unwrap();
    }

    fn page(title: &str, tags: &str, body: &str) -> String {
        format!("---\ntitle: {title}\nsummary: s\ntags: [{tags}]\nupdated: 2026-11-19\n---\n\n# {title}\n\n{body}\n")
    }

    fn count(r: &Report, class: &str) -> usize {
        r.classes.iter().find(|(c, _)| *c == class).unwrap().1.len()
    }

    #[test]
    fn a_clean_vault_reads_zero_and_each_drift_counts_in_its_class() {
        let root = vault("drift");
        write(
            &root,
            "knowledge/domains.toml",
            "[[domain]]\nid = \"core/ops\"\nis = \"how we ship\"\ncanonical = [\"LSD/ci.md\"]\n\n[[domain]]\nid = \"projects/trader\"\nis = \"the bot\"\n",
        );
        write(
            &root,
            "knowledge/core/ops/ci.md",
            &page("CI", "ops, reference", "see LSD/ci.md"),
        );
        write(
            &root,
            "knowledge/projects/trader/risk.md",
            &page("Risk rules", "project", "x"),
        );
        let p = config::test_profile(root.to_str().unwrap());
        crate::knowledge::write_schema(&p).unwrap();
        let clean = lint(&p, &List::default()).unwrap();
        assert_eq!(clean.total(), 0, "{:?}", clean.classes);

        write(
            &root,
            "knowledge/software/a.md",
            &page("Fleet gotchas", "software", "x"),
        );
        write(
            &root,
            "knowledge/software/fleet-gotchas-2026-11-09.md",
            &page(
                "Fleet gotchas 2026-11-09",
                "madeup",
                "[[knowledge/nowhere]]",
            ),
        );
        write(&root, "knowledge/software/hand.md", "# hand written\n");
        write(
            &root,
            "knowledge/core/ops/deploy.md",
            &page("Deploy", "ops", "no link"),
        );
        write(
            &root,
            "knowledge/projects/trader/ci.md",
            &page("CI", "project", "see LSD/ci.md"),
        );
        let r = lint(&p, &List::default()).unwrap();
        assert_eq!(count(&r, "unregistered"), 3);
        assert_eq!(count(&r, "dated_slug"), 1);
        assert_eq!(count(&r, "no_frontmatter"), 1);
        assert_eq!(count(&r, "unknown_tag"), 1);
        assert_eq!(count(&r, "near_duplicate_title"), 1);
        assert_eq!(count(&r, "broken_link"), 1);
        assert_eq!(count(&r, "core_no_canonical"), 1);
        assert_eq!(count(&r, "project_restates_core"), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_page_over_the_show_limit_is_oversize_and_one_at_it_is_not() {
        let root = vault("oversize");
        let at = page("At the limit", "software", "");
        let fill = crate::knowledge_read::PAGE_MAX - at.len();
        write(
            &root,
            "knowledge/software/at.md",
            &page("At the limit", "software", &"x".repeat(fill)),
        );
        write(
            &root,
            "knowledge/software/over.md",
            &page("Over the limit", "software", &"y".repeat(fill + 1)),
        );
        let p = config::test_profile(root.to_str().unwrap());
        let r = lint(&p, &List::default()).unwrap();
        let over = &r.classes.iter().find(|(c, _)| *c == "oversize").unwrap().1;
        assert_eq!(over.len(), 1, "{over:?}");
        assert!(
            over[0].starts_with("knowledge/software/over.md: "),
            "{over:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_canonical_doc_s_hub_line_that_opens_no_page_counts() {
        let root = vault("hublink");
        let doc = root.join("docs/ci.md");
        write(
            &root,
            "knowledge/core/ops/ci.md",
            &page(
                "CI",
                "ops",
                &format!("Canonical: `{}`. Findings here.", doc.display()),
            ),
        );
        write(
            &root,
            "docs/ci.md",
            "# CI\n\nHub page: `kblab knowledge show core/ops/ci`.\n",
        );
        let p = config::test_profile(root.to_str().unwrap());
        let r = lint(&p, &List::default()).unwrap();
        assert_eq!(count(&r, "hub_link_broken"), 0, "{:?}", r.classes);
        write(
            &root,
            "docs/ci.md",
            "# CI\n\nHub page: `kblab knowledge show core/ops/ci-split`.\n",
        );
        let r = lint(&p, &List::default()).unwrap();
        assert_eq!(count(&r, "hub_link_broken"), 1, "{:?}", r.classes);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_exported_repo_doc_no_domain_routes_counts_until_a_glob_routes_it() {
        let root = vault("unrouted");
        let toml =
            |globs: &str| format!("[[domain]]\nid = \"core/ops\"\nis = \"how we ship\"\n{globs}");
        write(&root, "knowledge/domains.toml", &toml(""));
        write(&root, ".repos/home/docs/a.md", "# A\n");
        let p = config::test_profile(root.to_str().unwrap());
        let r = lint(&p, &List::default()).unwrap();
        assert_eq!(count(&r, "repo_doc_unrouted"), 1, "{:?}", r.classes);
        write(
            &root,
            "knowledge/domains.toml",
            &toml("repo_docs = [\"home/docs/*.md\"]\n"),
        );
        let r = lint(&p, &List::default()).unwrap();
        assert_eq!(count(&r, "repo_doc_unrouted"), 0, "{:?}", r.classes);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_schema_example_and_code_snippets_are_not_broken_links() {
        let root = vault("nolink");
        write(
            &root,
            "knowledge/SCHEMA.md",
            "# Schema\n\n[[knowledge/subjects/software/example]]\n",
        );
        write(
            &root,
            "knowledge/a.md",
            &page(
                "A",
                "software, reference",
                "```bash\nif [[ -n \"$a\" ]]; then\n```\nand `[[target]]`\n\n[[knowledge/gone]]",
            ),
        );
        let r = lint(
            &config::test_profile(root.to_str().unwrap()),
            &List::default(),
        )
        .unwrap();
        // negative control: the real dead link in the same page still counts
        assert_eq!(
            r.classes
                .iter()
                .find(|(c, _)| *c == "broken_link")
                .unwrap()
                .1,
            vec!["knowledge/a.md -> [[knowledge/gone]]".to_string()]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_repo_export_link_is_broken_only_when_its_export_lacks_the_doc() {
        let root = vault("repos");
        write(
            &root,
            "knowledge/a.md",
            &page(
                "A",
                "software, reference",
                "[[.repos/home-config/README]] [[.repos/home-config/docs/gone]]",
            ),
        );
        let p = config::test_profile(root.to_str().unwrap());
        // this machine has no export: neither link counts
        assert_eq!(broken_links(&p, None).unwrap().len(), 0);
        write(&root, ".repos/home-config/README.md", "# r\n");
        let broken = broken_links(&p, None).unwrap();
        assert_eq!(broken.len(), 1, "only the renamed doc breaks");
        let _ = fs::remove_dir_all(&root);
    }

    /// A clone at `<tmp>/home` whose `origin/main` has `files` and whose working tree does not:
    /// the local branch lags origin.
    fn clone_behind_origin(files: &[&str]) -> PathBuf {
        let checkout = std::env::temp_dir()
            .join(format!("notes-klint-origin-{}", std::process::id()))
            .join("home");
        let _ = fs::remove_dir_all(&checkout);
        for f in files {
            write(&checkout, f, "# doc\n");
        }
        let git = |args: &[&str]| {
            agent_core::git_fixture::git(&checkout, args);
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "docs"]);
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        for f in files {
            fs::remove_file(checkout.join(f)).unwrap();
        }
        checkout
    }

    #[test]
    fn a_repo_export_link_older_than_the_hub_is_not_broken_while_origin_has_the_doc() {
        let root = vault("stale");
        let checkout = clone_behind_origin(&["README.md", "docs/new.md"]);
        let map = project_map::Registry::parse(&format!(
            r#"{{"paths": {{"{}": "home"}}, "trackers": {{"home": {{"type": "infra"}}}}}}"#,
            checkout.display()
        ))
        .unwrap();
        write(
            &root,
            "knowledge/a.md",
            &page(
                "A",
                "software, reference",
                "[[.repos/home/docs/new]] [[.repos/home/docs/gone]]",
            ),
        );
        // This machine's export predates the hub: it has the repo, not the new doc.
        write(&root, ".repos/home/README.md", "# r\n");
        let p = config::test_profile(root.to_str().unwrap());
        // negative control: with no map to find the clone, the stale export reads both as broken
        assert_eq!(broken_links(&p, None).unwrap().len(), 2);
        assert_eq!(
            broken_links(&p, Some(&map)).unwrap(),
            vec!["knowledge/a.md -> [[.repos/home/docs/gone]]".to_string()],
            "only the doc origin lacks breaks"
        );
        assert!(
            root.join(".repos/home/docs/new.md").is_file(),
            "the export is refreshed, so the link opens"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(checkout.parent().unwrap());
    }

    #[test]
    fn with_no_registry_every_page_is_unregistered() {
        let root = vault("noreg");
        write(
            &root,
            "knowledge/software/a.md",
            &page("A thing", "software", "x"),
        );
        let r = lint(
            &config::test_profile(root.to_str().unwrap()),
            &List::default(),
        )
        .unwrap();
        assert_eq!(count(&r, "unregistered"), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_retired_host_or_command_counts_only_with_the_list_and_only_where_it_reads_live() {
        let root = vault("retired");
        write(
            &root,
            "knowledge/domains.toml",
            "[[domain]]\nid = \"subjects/infra\"\nis = \"the home lab\"\n",
        );
        write(
            &root,
            "knowledge/subjects/infra/llm.md",
            &page(
                "Local models",
                "reference",
                "MLX runs on the Mac Studio.\nThe Mac Studio was sold 2026-11-10.\nStart it with `wave-start`.",
            ),
        );
        let p = config::test_profile(root.to_str().unwrap());
        let none = lint(&p, &List::default()).unwrap();
        assert_eq!(none.total(), 0, "{:?}", none.classes);
        let gone = retired::parse(
            "host\tmac-studio\tleft the home-config inventory\ncommand\twave-start\twas deleted\n",
        )
        .unwrap();
        let r = lint(&p, &gone).unwrap();
        assert_eq!(count(&r, "retired_host"), 1);
        assert_eq!(count(&r, "retired_command"), 1);
        assert_eq!(r.total(), 2);
        let _ = fs::remove_dir_all(&root);
    }
}
