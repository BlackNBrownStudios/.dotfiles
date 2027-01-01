//! `notes knowledge` - the write side of the compiled knowledge base under `knowledge/`.
//!
//! The nightly knowledge engine is a model with READ-only tools. It never writes a file: it
//! hands back a batch of ops as JSON, and `apply` is the one writer. That keeps every guard
//! in tested code instead of in a prompt:
//!
//!   - an op may only touch `knowledge/**/*.md`, never `knowledge/_log/`, the schema or the
//!     README (both generated: `write_schema`, `write_readme`);
//!   - a new page goes under a domain of the registry (`knowledge_registry.rs`), with a slug
//!     that names a topic, not a date;
//!   - tags come from the schema, and the vault sources an op cites are in its `sources`;
//!   - a core page links its canonical doc, and a project page never restates a core topic;
//!   - an update loses to a human edit made while the engine was running (`--started`);
//!   - an update may not drop an article's facts unsaid (`facts.rs`): it quotes what it removes and
//!     why, and the log says where it was and why it went;
//!   - an op may not add a line that names a retired host or command as live (`--retired`,
//!     `knowledge_retired.rs`), so a sold machine is never written back as a host;
//!   - a hand-written article is copied to `_log/originals/` the first time it is rewritten;
//!   - every date gets exactly one immutable log, `_log/YYYY/MM/YYYY-MM-DD.md`, which is also
//!     the checkpoint: git syncs it, so no machine re-runs a date another already did;
//!   - a batch with no gate is a hand batch: it names its `pass` and logs to
//!     `YYYY-MM-DD-<pass>.md`, which is no checkpoint, so the day is still compiled.
//!
//! `morning_lines` renders the knowledge half of the daily note's `## Morning` from those logs.

use crate::config::{self, Profile};
use crate::knowledge_gate::{Gate, Item, Kind as GateKind};
use crate::knowledge_read::PAGE_MAX;
use crate::knowledge_registry::{self as registry, Domain, Kind, Registry};
use crate::knowledge_repo::Read;
use crate::knowledge_retired::List;
use crate::{knowledge_lint, knowledge_mv, knowledge_repo, md, outbox};
use agent_core::cli::Logger;
use anyhow::{bail, Context, Result};
use chrono::{Duration, NaiveDate};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

mod due;
mod facts;
mod owed;
pub use due::due;
pub use owed::*;

const SCHEMA_TEMPLATE: &str = include_str!("knowledge_schema.md");
pub(crate) const SCHEMA_FILE: &str = "SCHEMA.md";
const README_TEMPLATE: &str = include_str!("knowledge_readme.md");
const README_FILE: &str = "README.md";
const LOG_DIR: &str = "_log";
/// The log section with one outcome per gated source, which `trace` reads.
const DISPOSITIONS: &str = "Dispositions";
/// A batch bigger than this is a model that lost the plot, not a busy night.
const MAX_OPS: usize = 20;
/// Frontmatter keys every article must carry.
pub(crate) const REQUIRED: [&str; 4] = ["title", "summary", "tags", "updated"];
/// How far back the daily note looks for logs it has not listed yet.
const NEW_SECTION_DAYS: i64 = 7;
/// A page may carry up to this many lines of a cited repo doc verbatim; more is a copy.
/// Provisional: revisit if the first three nightly runs that read repo docs show a false refusal.
const REPO_COPY_LINES: usize = 5;
/// Only a line this long counts toward [`REPO_COPY_LINES`]; a short line is a coincidence.
const REPO_COPY_MIN: usize = 40;
/// Excerpt length kept per source in the log.
const EXCERPT_MAX: usize = 1500;

#[derive(Deserialize)]
pub struct Batch {
    pub date: String,
    #[serde(default, deserialize_with = "null_default")]
    pub sources: Vec<Source>,
    #[serde(default, deserialize_with = "null_default")]
    pub ops: Vec<Op>,
    /// The cleanup pass a hand batch belongs to. Its log is `<date>-<pass>.md`, so the nightly
    /// still owes the day.
    #[serde(default)]
    pub pass: Option<String>,
}

/// A field the batch contract lets the model leave out reads the same when it writes `null`
/// (the model does, for a `why` on a source an op cites); one null must not refuse a whole day.
fn null_default<'de, D, T>(d: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize)]
pub struct Source {
    pub id: String,
    pub path: String,
    #[serde(default, deserialize_with = "null_default")]
    pub excerpt: String,
    /// For a source no op uses: why nothing in it was kept. The log's Dispositions show it.
    #[serde(default, deserialize_with = "null_default")]
    pub why: String,
}

#[derive(Deserialize)]
pub struct Op {
    /// `create`, `update`, or `domain` (register a domain: `id`, `is`, `aliases`, `canonical`)
    pub op: String,
    /// vault-relative, e.g. `knowledge/software/infra/litellm-gateway.md`
    #[serde(default, deserialize_with = "null_default")]
    pub path: String,
    /// the whole new file, frontmatter included
    #[serde(default, deserialize_with = "null_default")]
    pub content: String,
    /// a `domain` op's id, `is` line, aliases and canonical docs (`knowledge_registry::Domain`)
    #[serde(default, deserialize_with = "null_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_default")]
    pub is: String,
    #[serde(default, deserialize_with = "null_default")]
    pub aliases: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub canonical: Vec<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub reason: String,
    #[serde(default, deserialize_with = "null_default")]
    pub sources: Vec<String>,
    /// the old lines an update removes on purpose, each with its why (`facts.rs`)
    #[serde(default, deserialize_with = "null_default")]
    pub dropped: Vec<facts::Dropped>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub created: usize,
    pub updated: usize,
    pub rejected: usize,
    pub domains: usize,
    /// todo items added to the outbox
    pub routed: usize,
    pub log: PathBuf,
}

/// `---`-fenced `key: value` frontmatter at the very top of `content`. Values are raw strings.
pub(crate) fn frontmatter(content: &str) -> Option<BTreeMap<String, String>> {
    let rest = content.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    let mut out = BTreeMap::new();
    for line in rest[..end].lines() {
        if let Some((k, v)) = line.split_once(':') {
            if !k.starts_with(' ') && !k.is_empty() {
                out.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    Some(out)
}

pub fn log_path(p: &Profile, date: NaiveDate) -> PathBuf {
    p.knowledge
        .join(LOG_DIR)
        .join(date.format("%Y").to_string())
        .join(date.format("%m").to_string())
        .join(format!("{}.md", date.format("%Y-%m-%d")))
}

/// A hand batch's log, beside the day's own and never read as one (`log_dates`).
fn pass_log_path(p: &Profile, date: NaiveDate, pass: &str) -> Result<PathBuf> {
    if pass.is_empty()
        || !pass
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        bail!("pass `{pass}` is not a slug (a-z, 0-9, -)");
    }
    Ok(log_path(p, date).with_file_name(format!("{}-{pass}.md", date.format("%Y-%m-%d"))))
}

/// A batch applied with no gate must name its pass: under the day's own name its log would mark
/// the day compiled, and the nightly would never read that day's sources.
pub fn require_pass(batch_file: &Path) -> Result<()> {
    if parse_batch(batch_file)?.pass.is_none() {
        bail!("a batch with no --gate names its `pass` (\"pass\": \"docs-cleanup\"): its log would claim the day");
    }
    Ok(())
}

fn parse_batch(batch_file: &Path) -> Result<Batch> {
    let raw = fs::read_to_string(batch_file)
        .with_context(|| format!("reading {}", batch_file.display()))?;
    serde_json::from_str(&raw).context("parsing the ops batch")
}

/// The tag vocabulary: every backticked word in the template's `## Tags` section, plus the last
/// segment of each registered domain. The vault's SCHEMA.md is generated from the same two, so
/// it is not read back.
pub(crate) fn tag_vocab(reg: Option<&Registry>) -> HashSet<String> {
    let lines = md::section_lines(SCHEMA_TEMPLATE, "Tags").unwrap_or_default();
    let mut out = HashSet::new();
    for line in lines {
        for (i, part) in line.split('`').enumerate() {
            if i % 2 == 1 && !part.is_empty() {
                out.insert(part.to_string());
            }
        }
    }
    out.extend(reg.into_iter().flat_map(|r| r.leaves()).map(str::to_string));
    out
}

/// True when a file stem carries a date (`YYYY-MM`, so `YYYY-MM-DD` too) as its own segment: a
/// day's diary, not a topic. `cve-2024-12345` is a topic: its digits run on past the month.
pub(crate) fn dated(stem: &str) -> bool {
    let b = stem.as_bytes();
    let edge = |i: usize| b.get(i).is_none_or(|c| matches!(c, b'-' | b'_'));
    (0..b.len().saturating_sub(6)).any(|i| {
        let w = &b[i..i + 7];
        (i == 0 || edge(i - 1))
            && edge(i + 7)
            && w[..4].iter().all(u8::is_ascii_digit)
            && (w[..2] == *b"19" || w[..2] == *b"20")
            && w[4] == b'-'
            && matches!((w[5], w[6]), (b'0', b'1'..=b'9') | (b'1', b'0'..=b'2'))
    })
}

/// A title or slug reduced to its lowercase words, so `Release process` and `release-process`
/// compare equal.
pub(crate) fn normalize(s: &str) -> String {
    s.to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The article's title: frontmatter `title`, else its file stem.
pub(crate) fn title_of(file: &Path, content: &str) -> String {
    frontmatter(content)
        .and_then(|fm| fm.get("title").cloned())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            file.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
}

/// The topics core already covers: every core page's title and slug (a hub's `index` slug
/// aside), normalized. A project page with one of these titles restates core.
pub(crate) fn core_topics(p: &Profile, reg: &Registry) -> HashSet<String> {
    let mut out = HashSet::new();
    for f in articles(p) {
        if !reg
            .find(&p.knowledge, &f)
            .is_some_and(|d| d.kind() == Kind::Core)
        {
            continue;
        }
        let content = fs::read_to_string(&f).unwrap_or_default();
        out.insert(normalize(&title_of(&f, &content)));
        let stem = f.file_stem().unwrap_or_default().to_string_lossy();
        if stem != "index" {
            out.insert(normalize(&stem));
        }
    }
    out
}

/// Why a page breaks its domain's kind rule, if it does: a core page that links none of the
/// domain's canonical docs, or a project page titled like a core topic.
pub(crate) fn kind_violation(
    d: &Domain,
    title: &str,
    content: &str,
    core: &HashSet<String>,
) -> Option<String> {
    match d.kind() {
        Kind::Core
            if !d.canonical.is_empty() && !d.canonical.iter().any(|c| content.contains(c)) =>
        {
            Some(format!(
                "a `{}` page links none of its canonical docs ({})",
                d.id,
                d.canonical.join(", ")
            ))
        }
        Kind::Project if core.contains(&normalize(title)) => Some(format!(
            "restates the core topic `{title}`: link the core hub instead"
        )),
        _ => None,
    }
}

/// A source path in the vault (the rest are named by absolute or `~` path).
fn in_vault(path: &str) -> bool {
    !path.starts_with('/') && !path.starts_with('~')
}

/// A `sources` entry or source path as one comparable form: no brackets, quotes or `.md`.
fn source_key(s: &str) -> String {
    let t = s.trim().trim_matches('"').trim_start_matches("[[");
    let t = t.trim_end_matches("]]");
    t.strip_suffix(".md").unwrap_or(t).to_string()
}

pub(crate) fn list_tags(raw: &str) -> Vec<String> {
    raw.trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Every article under `knowledge/`: markdown, outside `_log/`, not the schema.
pub(crate) fn articles(p: &Profile) -> Vec<PathBuf> {
    fn walk(dir: &Path, skip: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            if hidden || path == skip {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&path, skip, out),
                Ok(_) if path.extension().and_then(|x| x.to_str()) == Some("md") => out.push(path),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&p.knowledge, &p.knowledge.join(LOG_DIR), &mut out);
    let generated = [p.knowledge.join(SCHEMA_FILE), p.knowledge.join(README_FILE)];
    out.retain(|f| !generated.contains(f));
    out.sort();
    out
}

/// The schema: the built-in template with the vault's registry in its `## Domains` section.
pub fn schema(reg: Option<&Registry>) -> String {
    SCHEMA_TEMPLATE
        .replace("{{domains}}", &registry::render(reg))
        .replace("{{page_max}}", &PAGE_MAX.to_string())
}

/// Regenerate `knowledge/SCHEMA.md` from the template and the registry. Returns the file.
pub fn write_schema(p: &Profile) -> Result<PathBuf> {
    let file = p.knowledge.join(SCHEMA_FILE);
    let reg = registry::load(p)?;
    fs::create_dir_all(&p.knowledge)?;
    md::write_atomic(&file, &schema(reg.as_ref()))?;
    Ok(file)
}

/// The health line: articles, lint drift per class, the last compiled log, and whether retired
/// names were checked (only `apply` has the retired list; `init` and `domain add` do not).
fn health(p: &Profile, gone: &List, today: NaiveDate) -> Result<String> {
    let r = crate::knowledge_lint::lint(p, gone)?;
    let drift: Vec<String> = r
        .classes
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(c, v)| format!("{c} {}", v.len()))
        .collect();
    let lint = match drift.is_empty() {
        true => "lint 0".to_string(),
        false => format!("lint {} ({})", r.total(), drift.join(", ")),
    };
    let done = log_dates(p);
    let compiled = match done.last() {
        Some(d) => format!(
            "last compiled [[{}]], pending {} day(s)",
            config::wikilink(&p.root, &log_path(p, *d)),
            pending(p, today).len()
        ),
        None => "nothing compiled yet".to_string(),
    };
    let retired = match gone.is_empty() {
        true => ", retired names not checked",
        false => "",
    };
    let articles = match r.articles {
        1 => "1 article".to_string(),
        n => format!("{n} articles"),
    };
    Ok(format!(
        "- As of {today}: {articles}, {lint}{retired}, {compiled}."
    ))
}

/// Regenerate `knowledge/README.md`, the hub's front door: the template, the registry's domain
/// index and the health line. Returns the file.
pub fn write_readme(p: &Profile, gone: &List, today: NaiveDate) -> Result<PathBuf> {
    let file = p.knowledge.join(README_FILE);
    let reg = registry::load(p)?;
    let text = README_TEMPLATE
        .replace("{{health}}", &health(p, gone, today)?)
        .replace("{{domains}}", &registry::index(reg.as_ref()));
    fs::create_dir_all(&p.knowledge)?;
    md::write_atomic(&file, &text)?;
    Ok(file)
}

/// Write `knowledge/SCHEMA.md` and `knowledge/README.md`. Refuses to overwrite the schema unless
/// `force`; the README is always regenerated.
pub fn init(p: &Profile, log: &Logger, force: bool) -> Result<()> {
    let file = p.knowledge.join(SCHEMA_FILE);
    if file.exists() && !force {
        println!("{} exists (use --force to rewrite it)", file.display());
    } else {
        write_schema(p)?;
        log.info("knowledge", &format!("wrote {}", file.display()));
        println!("{}", file.display());
    }
    let today = chrono::Local::now().date_naive();
    println!("{}", write_readme(p, &List::default(), today)?.display());
    Ok(())
}

/// Where an op may write, or why it may not.
fn target(p: &Profile, rel: &str) -> Result<PathBuf, String> {
    let rel_path = Path::new(rel);
    if !rel_path
        .components()
        .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err("path must be vault-relative with no `..`".into());
    }
    let file = p.root.join(rel_path);
    if !file.starts_with(&p.knowledge) {
        return Err("path is outside knowledge/".into());
    }
    if file.starts_with(p.knowledge.join(LOG_DIR)) {
        return Err("knowledge/_log/ is written by apply only".into());
    }
    if file == p.knowledge.join(SCHEMA_FILE) {
        return Err("the schema is written by `notes knowledge init` only".into());
    }
    if file == p.knowledge.join(README_FILE) {
        return Err("the README is generated by `notes knowledge` only".into());
    }
    if file.extension().and_then(|x| x.to_str()) != Some("md") {
        return Err("only .md files".into());
    }
    Ok(file)
}

fn mtime_secs(f: &Path) -> Option<i64> {
    let t = fs::metadata(f).ok()?.modified().ok()?;
    let d = t.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(d.as_secs() as i64)
}

/// What every op in one batch is checked against, read once per batch.
struct Rules<'a> {
    vocab: HashSet<String>,
    registry: Option<Registry>,
    core: HashSet<String>,
    /// source id -> path, for the batch's sources
    sources: BTreeMap<String, String>,
    retired: &'a List,
}

/// Check one op against the vault as it stands. Ok = the file to write; Err = why not.
fn check(
    p: &Profile,
    op: &Op,
    started: Option<i64>,
    rules: &Rules<'_>,
    warnings: &mut Vec<String>,
) -> Result<PathBuf, String> {
    let file = target(p, &op.path)?;
    let Some(fm) = frontmatter(&op.content) else {
        return Err("content has no frontmatter".into());
    };
    let missing: Vec<&str> = REQUIRED
        .iter()
        .copied()
        .filter(|k| fm.get(*k).is_none_or(|v| v.is_empty() || v == "[]"))
        .collect();
    if !missing.is_empty() {
        return Err(format!("frontmatter is missing {}", missing.join(", ")));
    }
    let unknown: Vec<String> = list_tags(&fm["tags"])
        .into_iter()
        .filter(|t| !rules.vocab.contains(t))
        .map(|t| format!("`{t}`"))
        .collect();
    if !unknown.is_empty() {
        return Err(format!("tag {} is not in the schema", unknown.join(", ")));
    }
    let domain = rules
        .registry
        .as_ref()
        .and_then(|r| r.find(&p.knowledge, &file));
    let unregistered = rules.registry.is_some() && domain.is_none();
    match op.op.as_str() {
        "create" => {
            if file.exists() {
                return Err("create on a file that exists (use update)".into());
            }
            if unregistered {
                return Err(
                    "not under a registered domain (knowledge/domains.toml); register one with `notes knowledge domain add`"
                        .into(),
                );
            }
            if dated(&file.file_stem().unwrap_or_default().to_string_lossy()) {
                return Err(
                    "the slug carries a date: name the topic, and put the date in the body".into(),
                );
            }
        }
        "update" => {
            if !file.exists() {
                return Err("update on a file that does not exist (use create)".into());
            }
            if let (Some(start), Some(m)) = (started, mtime_secs(&file)) {
                if m > start {
                    return Err("the file changed while the engine was running".into());
                }
            }
            // A backfill day compiles an old date: it may add to an article, never age it.
            let day = |fm: &BTreeMap<String, String>, k: &str| {
                fm.get(k)
                    .and_then(|v| v.get(..10))
                    .and_then(|v| NaiveDate::parse_from_str(v, "%Y-%m-%d").ok())
            };
            if let Some(was) = fs::read_to_string(&file).ok().and_then(|t| frontmatter(&t)) {
                for k in ["updated", "reviewed"] {
                    if let (Some(a), Some(b)) = (day(&was, k), day(&fm, k)) {
                        if b < a {
                            return Err(format!("moves `{k}` back from {a} to {b}"));
                        }
                    }
                }
            }
            // A page from before the registry is still updated in place, so its facts keep
            // landing; `notes knowledge lint` counts it until it moves.
            if unregistered {
                warnings.push(format!("`{}`: not under a registered domain", op.path));
            }
        }
        other => return Err(format!("unknown op `{other}`")),
    }
    if let Some(why) =
        domain.and_then(|d| kind_violation(d, &fm["title"], &op.content, &rules.core))
    {
        return Err(why);
    }
    let listed: HashSet<String> = fm
        .get("sources")
        .map(|s| list_tags(s).iter().map(|e| source_key(e)).collect())
        .unwrap_or_default();
    let unlisted: Vec<&str> = op
        .sources
        .iter()
        .filter_map(|id| rules.sources.get(id))
        .filter(|path| in_vault(path) && !listed.contains(&source_key(path)))
        .map(String::as_str)
        .collect();
    if !unlisted.is_empty() {
        return Err(format!(
            "frontmatter `sources` does not list {}",
            unlisted.join(", ")
        ));
    }
    let repo: Vec<&str> = op
        .sources
        .iter()
        .filter_map(|id| rules.sources.get(id))
        .map(String::as_str)
        .filter(|path| knowledge_repo::is_repo_source(path))
        .collect();
    if !repo.is_empty() {
        repo_source_guards(p, &file, &op.content, &repo)?;
    }
    // A stale line the page already had is lint's to count; a write may not add one.
    let old = if op.op == "update" {
        fs::read_to_string(&file).unwrap_or_default()
    } else {
        String::new()
    };
    if let Some(h) = rules.retired.added(&old, &op.content).first() {
        return Err(format!(
            "line {} names `{}` as live, but it {}: say on that line that it is sold, retired or replaced, or drop the claim",
            h.line, h.retired.name, h.retired.why
        ));
    }
    Ok(file)
}

/// What an op that cites an exported repo doc may not do: land under `projects/*` (a repo doc's
/// project content is canonical in its repo), or restate the doc, which is more than
/// `REPO_COPY_LINES` lines of at least `REPO_COPY_MIN` characters appearing verbatim in a cited one.
fn repo_source_guards(
    p: &Profile,
    file: &Path,
    content: &str,
    cited: &[&str],
) -> Result<(), String> {
    if file
        .strip_prefix(&p.knowledge)
        .is_ok_and(|rel| rel.starts_with("projects"))
    {
        return Err(format!(
            "cites a repo doc ({}) but lands under projects/*: a repo doc is link-only for a project, its content is canonical in the repo",
            cited[0]
        ));
    }
    let texts: Vec<String> = cited
        .iter()
        .map(|path| fs::read_to_string(p.vault.join(path)).unwrap_or_default())
        .collect();
    let lines: HashSet<&str> = texts
        .iter()
        .flat_map(|t| t.lines().map(str::trim))
        .collect();
    let copied = content
        .lines()
        .map(str::trim)
        .filter(|l| l.chars().count() >= REPO_COPY_MIN && lines.contains(l))
        .count();
    if copied > REPO_COPY_LINES {
        return Err(format!(
            "copies {copied} lines of at least {REPO_COPY_MIN} characters from {}: it stays canonical in its repo, so link it and write only what holds beyond that system",
            cited.join(", ")
        ));
    }
    Ok(())
}

/// A source as the log names it: a wikilink in the vault; outside it (a session wind-down) a
/// backticked path, and the log's excerpt is the copy.
fn source_ref(path: &str) -> String {
    if in_vault(path) {
        format!("[[{}]]", path.strip_suffix(".md").unwrap_or(path))
    } else {
        format!("`{path}`")
    }
}

fn source_heading(s: &Source) -> String {
    format!("### {}: {}", s.id, source_ref(&s.path))
}

/// ` (s1, s2)`: the source ids a Changes line cites, or nothing.
fn cites(ids: &[String]) -> String {
    if ids.is_empty() {
        String::new()
    } else {
        format!(" ({})", ids.join(", "))
    }
}

fn excerpt(s: &str) -> String {
    let mut cut: String = s.chars().take(EXCERPT_MAX).collect();
    if cut.len() < s.len() {
        cut.push_str(" ...");
    }
    cut.lines()
        .map(|l| format!("> {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The batch file parsed, with its date and the log it writes, or refused whole.
fn read_batch(
    p: &Profile,
    batch_file: &Path,
    gate: Option<&Gate>,
) -> Result<(Batch, NaiveDate, PathBuf)> {
    let batch = parse_batch(batch_file)?;
    let date = NaiveDate::parse_from_str(&batch.date, "%Y-%m-%d")
        .with_context(|| format!("batch date `{}` is not YYYY-MM-DD", batch.date))?;
    // A gate makes it the nightly's batch: a `pass` its model wrote never moves the checkpoint.
    let log_file = match (&batch.pass, gate) {
        (Some(pass), None) => pass_log_path(p, date, pass)?,
        _ => log_path(p, date),
    };
    refuse_batch(&batch, gate, &log_file)?;
    Ok((batch, date, log_file))
}

impl<'a> Rules<'a> {
    /// The rules a page op is checked against: the registry's tag vocabulary and core topics, the
    /// batch's sources, and the retired list.
    fn new(
        p: &Profile,
        reg: Option<Registry>,
        batch: &Batch,
        gate: Option<&Gate>,
        retired: &'a List,
    ) -> Self {
        Rules {
            vocab: tag_vocab(reg.as_ref()),
            core: reg.as_ref().map(|r| core_topics(p, r)).unwrap_or_default(),
            sources: source_paths(batch, gate),
            registry: reg,
            retired,
        }
    }
}

/// Every page op with its verdict: each on its own first, then the facts across the batch, so a
/// fact moved to another page counts as kept only when that page is written.
fn verdicts<'a>(
    p: &Profile,
    ops: &'a [Op],
    started: Option<i64>,
    rules: &Rules<'_>,
    warnings: &mut Vec<String>,
) -> Vec<(&'a Op, Result<PathBuf, String>)> {
    let mut seen = HashSet::new();
    let mut checked = Vec::new();
    for op in ops.iter().filter(|o| o.op != "domain") {
        let verdict = if seen.insert(op.path.clone()) {
            check(p, op, started, rules, warnings)
        } else {
            Err("a second op on the same path in one batch".into())
        };
        checked.push((op, verdict));
    }
    warnings.extend(facts::refuse_losses(&mut checked));
    checked
}

/// Apply a batch (see the module doc). Rejected ops are recorded, not fatal; a malformed batch,
/// an already-logged date or a batch over `MAX_OPS` is refused whole.
pub fn apply(
    p: &Profile,
    log: &Logger,
    batch_file: &Path,
    started: Option<i64>,
    dry_run: bool,
    gate: Option<&Gate>,
    retired: &List,
) -> Result<Outcome> {
    let (batch, date, log_file) = read_batch(p, batch_file, gate)?;

    let mut out = Outcome {
        log: log_file.clone(),
        ..Default::default()
    };
    let mut compiled = Compiled::new(&batch);
    // Domains first, so a page in the same batch can land in a domain it registers.
    let mut reg = registry::load(p)?;
    let run = BatchRun {
        p,
        log,
        date,
        dry_run,
    };
    let mut changes = apply_domains(
        &run,
        batch.ops.iter().filter(|o| o.op == "domain"),
        &mut reg,
        &mut out,
        &mut compiled,
    )?;

    let rules = Rules::new(p, reg, &batch, gate, retired);
    let mut warnings = Vec::new();

    let checked = verdicts(p, &batch.ops, started, &rules, &mut warnings);
    changes.extend(apply_pages(
        p,
        checked,
        &rules,
        dry_run,
        &mut out,
        &mut compiled,
        &mut warnings,
    )?);

    let items = items_of(&batch, gate);
    let dispositions = settle(p, log, &items, &compiled, dry_run, &mut out)?;
    let backfill = is_backfill(p, date);
    let s = render_log(&batch, &changes, &warnings, &dispositions, &items, backfill);

    if dry_run {
        print!("{s}");
    } else {
        fs::create_dir_all(log_file.parent().unwrap())?;
        md::write_atomic(&log_file, &s)?;
        after_log(p, log, retired, &items, &compiled);
        log.info("knowledge", &format!("{}: {}", batch.date, counts(&out)));
    }
    println!("{} -> {}", counts(&out), log_file.display());
    Ok(out)
}

/// The batch's counts, as the log line and the closing line print them.
fn counts(out: &Outcome) -> String {
    format!(
        "created {} updated {} rejected {} domains {} routed {}",
        out.created, out.updated, out.rejected, out.domains, out.routed
    )
}

/// Each checked page op: a rejection is counted and logged with its sources marked refused; an
/// accepted one is recorded against its sources and, unless `dry_run`, written. Returns the
/// log's change lines.
fn apply_pages(
    p: &Profile,
    checked: Vec<(&Op, Result<PathBuf, String>)>,
    rules: &Rules<'_>,
    dry_run: bool,
    out: &mut Outcome,
    compiled: &mut Compiled<'_>,
    warnings: &mut Vec<String>,
) -> Result<Vec<String>> {
    let mut changes = Vec::new();
    for (op, verdict) in checked {
        let file = match verdict {
            Ok(f) => f,
            Err(why) => {
                out.rejected += 1;
                eprintln!("rejected {}: {why}", op.path);
                changes.push(format!("- rejected `{}`: {why}", op.path));
                compiled.refused.extend(op.sources.iter().cloned());
                continue;
            }
        };
        for id in op
            .sources
            .iter()
            .filter(|id| !rules.sources.contains_key(*id))
        {
            warnings.push(format!("`{}`: cites unknown source `{id}`", op.path));
        }
        let link = config::wikilink(&p.root, &file);
        let verb = if op.op == "create" {
            "created"
        } else {
            "updated"
        };
        for id in &op.sources {
            compiled
                .pages
                .entry(id.clone())
                .or_default()
                .push(format!("[[{link}]]"));
        }
        changes.push(format!(
            "- {verb} [[{link}]]: {}{}",
            op.reason.trim(),
            cites(&op.sources)
        ));
        changes.extend(facts::log_lines(op, &file));
        if op.op == "create" {
            out.created += 1;
        } else {
            out.updated += 1;
        }
        if !dry_run {
            write_page(p, op, &file)?;
        }
    }
    Ok(changes)
}

/// Write one accepted page, keeping the original of an updated one first.
fn write_page(p: &Profile, op: &Op, file: &Path) -> Result<()> {
    if op.op == "update" {
        snapshot_original(p, file)?;
    }
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    md::write_atomic(file, &op.content)
}

/// What follows a written log, each step a warning on failure: the log is the date's checkpoint, so
/// an error here would mark a night as failed that applied. The README is regenerated, the repo
/// docs the batch read are ledgered, and a hub section an engine update dropped returns.
fn after_log(p: &Profile, log: &Logger, retired: &List, items: &[Item], compiled: &Compiled) {
    if let Err(e) = write_readme(p, retired, chrono::Local::now().date_naive()) {
        log.warn("knowledge", &format!("README not regenerated: {e:#}"));
    }
    let verdict = |i: &Item| {
        if compiled.pages.contains_key(&i.id) {
            Read::Kept
        } else if compiled.refused.contains(&i.id) {
            Read::Refused
        } else if i.read.is_some() && compiled.why.contains_key(i.id.as_str()) {
            Read::Rejected
        } else {
            Read::Kept
        }
    };
    // The day the run read them, not the batch's: a catch-up night carries a past date, and the
    // rejected wait counts from the read.
    let today = chrono::Local::now().date_naive().to_string();
    crate::knowledge_repo::ledger(p, items, verdict, &today, log);
    if let Err(e) = crate::knowledge_hubs::refresh(p, log) {
        log.warn("knowledge", &format!("repo docs not linked: {e:#}"));
    }
}

/// Why a batch is refused whole: its date already has a log, it has more than `MAX_OPS` ops, or
/// the gate it came with is for another day.
fn refuse_batch(batch: &Batch, gate: Option<&Gate>, log_file: &Path) -> Result<()> {
    if log_file.exists() {
        bail!(
            "{} already exists: that date was applied",
            log_file.display()
        );
    }
    if batch.ops.len() > MAX_OPS {
        bail!("{} ops in one batch (max {MAX_OPS})", batch.ops.len());
    }
    if let Some(g) = gate.filter(|g| g.date != batch.date) {
        bail!(
            "the gate is for {} and the batch for {}",
            g.date,
            batch.date
        );
    }
    Ok(())
}

/// Source id -> path, for the ids an op may cite: the batch's sources and every gate item.
fn source_paths(batch: &Batch, gate: Option<&Gate>) -> BTreeMap<String, String> {
    let mut sources: BTreeMap<String, String> = batch
        .sources
        .iter()
        .map(|s| (s.id.clone(), s.path.clone()))
        .collect();
    for i in gate.into_iter().flat_map(|g| &g.items) {
        sources.insert(i.id.clone(), i.path.clone());
    }
    sources
}

/// What gets a disposition: every item the gate saw, or with no gate every source the batch names.
fn items_of(batch: &Batch, gate: Option<&Gate>) -> Vec<Item> {
    match gate {
        Some(g) => g.items.clone(),
        None => batch
            .sources
            .iter()
            .map(|s| Item {
                id: s.id.clone(),
                path: s.path.clone(),
                read: Some(s.path.clone()),
                ..Default::default()
            })
            .collect(),
    }
}

/// The model's reason per source id, for the sources no op cites.
fn reasons(batch: &Batch) -> BTreeMap<&str, &str> {
    batch
        .sources
        .iter()
        .filter(|s| !s.why.trim().is_empty())
        .map(|s| (s.id.as_str(), s.why.trim()))
        .collect()
}

/// Where a batch's ops are applied: the vault and its log, the batch's date, and whether the run
/// only shows what it would write.
struct BatchRun<'a> {
    p: &'a Profile,
    log: &'a Logger,
    date: NaiveDate,
    dry_run: bool,
}

/// Register each domain op the registry accepts, and return its Changes lines. A vault with no
/// registry refuses every one: the first domain turns the registry rules on for every page, so
/// a person makes it. The sources a domain op cites are recorded in `c` like a page op's.
fn apply_domains<'a>(
    run: &BatchRun,
    ops: impl Iterator<Item = &'a Op>,
    reg: &mut Option<registry::Registry>,
    out: &mut Outcome,
    c: &mut Compiled,
) -> Result<Vec<String>> {
    let mut changes = Vec::new();
    for op in ops {
        let d = Domain {
            id: op.id.trim().to_string(),
            is: op.is.trim().to_string(),
            aliases: op.aliases.clone(),
            canonical: op.canonical.clone(),
            repo_docs: Vec::new(),
        };
        let verdict = match reg.as_ref() {
            None => Err("the vault has no registry yet: its first domain is registered by hand (`notes knowledge domain add`)".to_string()),
            Some(r) => r.check_new(&d).map_err(|e| format!("{e:#}")),
        };
        if let Err(why) = verdict {
            out.rejected += 1;
            eprintln!("rejected domain {}: {why}", d.id);
            changes.push(format!("- rejected domain `{}`: {why}", d.id));
            c.refused.extend(op.sources.iter().cloned());
            continue;
        }
        out.domains += 1;
        for id in &op.sources {
            c.pages
                .entry(id.clone())
                .or_default()
                .push(format!("domain `{}`", d.id));
        }
        changes.push(format!(
            "- registered domain `{}`: {}{}",
            d.id,
            d.is,
            cites(&op.sources)
        ));
        if !run.dry_run {
            registry::add(run.p, run.log, d.clone(), run.date)?;
        }
        if let Some(r) = reg.as_mut() {
            r.domain.push(d);
        }
    }
    Ok(changes)
}

/// What the batch's page ops did with each source id.
struct Compiled<'a> {
    /// source id -> the pages it went into
    pages: BTreeMap<String, Vec<String>>,
    /// the ids every op citing them was refused
    refused: HashSet<String>,
    /// the model's reason for a source no op cites
    why: BTreeMap<&'a str, &'a str>,
}

impl<'a> Compiled<'a> {
    /// Nothing compiled yet, with the model's reasons from `batch`.
    fn new(batch: &'a Batch) -> Self {
        Compiled {
            pages: BTreeMap::new(),
            refused: HashSet::new(),
            why: reasons(batch),
        }
    }
}

/// One Dispositions line per item: where it went. A todo list's open items are routed to the
/// outbox here, with the log, so a night that fails before it routes nothing.
fn settle(
    p: &Profile,
    log: &Logger,
    items: &[Item],
    c: &Compiled,
    dry_run: bool,
    out: &mut Outcome,
) -> Result<Vec<String>> {
    let mut dispositions = Vec::new();
    for item in items {
        let verdict = match item.kind {
            GateKind::Todo => {
                let mut added = 0;
                for block in &item.tasks {
                    if dry_run || outbox::append(p, log, block)? == outbox::Appended::Written {
                        added += 1;
                    }
                }
                out.routed += added;
                let waiting = item.tasks.len() - added;
                if waiting == 0 {
                    format!("routed to outbox: {added} item(s)")
                } else {
                    format!("routed to outbox: {added} item(s), {waiting} already waiting there")
                }
            }
            _ if item.read.is_none() => format!("skipped: {}", item.note),
            _ => match c.pages.get(&item.id) {
                Some(pages) => format!("compiled into {}", pages.join(", ")),
                None if c.refused.contains(&item.id) => {
                    "rejected: every op citing it was refused (see Changes)".to_string()
                }
                None => format!(
                    "rejected: {}",
                    c.why
                        .get(item.id.as_str())
                        .copied()
                        .unwrap_or("read, and no op cites it (no reason given)")
                ),
            },
        };
        let mut line = format!("- `{}` {}", item.id, source_ref(&item.path));
        if !item.part.is_empty() {
            line.push_str(&format!(" {}", item.part));
        }
        line.push_str(&format!(": {verdict}"));
        if item.read.is_some() && !item.note.is_empty() {
            line.push_str(&format!(" ({})", item.note));
        }
        dispositions.push(line);
    }
    Ok(dispositions)
}

/// The day's log: Changes, Warnings, Dispositions and the Sources with their excerpts.
fn render_log(
    batch: &Batch,
    changes: &[String],
    warnings: &[String],
    dispositions: &[String],
    items: &[Item],
    backfill: bool,
) -> String {
    let any_read = items.iter().any(|i| i.read.is_some());
    let mut s = format!(
        "---\ndate: {d}\ntags: [knowledge-log]\n{b}---\n\n# Knowledge log {d}\n\n## Changes\n",
        d = batch.date,
        b = if backfill { "backfill: true\n" } else { "" }
    );
    if changes.is_empty() {
        s.push_str(if any_read {
            "- none: nothing in the sources was worth keeping\n"
        } else {
            "- none: no source for the model to read\n"
        });
    }
    for c in changes {
        s.push_str(c);
        s.push('\n');
    }
    if !warnings.is_empty() {
        s.push_str("\n## Warnings\n");
        for w in warnings {
            s.push_str(&format!("- {w}\n"));
        }
    }
    if !dispositions.is_empty() {
        s.push_str(&format!("\n## {DISPOSITIONS}\n"));
        for d in dispositions {
            s.push_str(d);
            s.push('\n');
        }
    }
    s.push_str("\n## Sources\n");
    for src in &batch.sources {
        s.push_str(&format!("\n{}\n", source_heading(src)));
        if !src.excerpt.trim().is_empty() {
            s.push_str(&format!("{}\n", excerpt(src.excerpt.trim())));
        }
    }
    s
}

/// The first time the engine rewrites an article it did not write (no `sources:` key), keep the
/// human's version beside the logs. Once only: later versions are the engine's and git has them.
fn snapshot_original(p: &Profile, file: &Path) -> Result<()> {
    let old = fs::read_to_string(file)?;
    if frontmatter(&old).is_some_and(|fm| fm.contains_key("sources")) {
        return Ok(());
    }
    let rel = file.strip_prefix(&p.knowledge).unwrap_or(file);
    let copy = p.knowledge.join(LOG_DIR).join("originals").join(rel);
    if copy.exists() {
        return Ok(());
    }
    fs::create_dir_all(copy.parent().unwrap())?;
    fs::write(&copy, old)?;
    Ok(())
}

/// The knowledge line of the daily note's `## Morning`: ONE line counting the articles created
/// and updated by every log from the last week newer than the newest log the previous note links,
/// linking the newest of them. The articles themselves are in that log and the knowledge MOC (a
/// footer link), so listing them here repeated both; it ran to 18 lines after a three-log week.
///
/// Keyed on a DATE read from the previous note, not on the previous note containing each link:
/// the "nothing new" line links the last log too, so a quiet day still carries the key forward
/// and a log listed two notes ago is not listed again.
pub fn morning_lines(p: &Profile, prev_note: Option<&str>, today: NaiveDate) -> String {
    let listed = prev_note.and_then(newest_linked_log);
    let (mut created, mut updated) = (0, 0);
    let mut span: Option<(NaiveDate, NaiveDate)> = None;
    for back in (1..=NEW_SECTION_DAYS).rev() {
        let date = today - Duration::days(back);
        if listed.is_some_and(|l| date <= l) {
            continue;
        }
        let Ok(content) = fs::read_to_string(log_path(p, date)) else {
            continue;
        };
        let lines = md::section_lines(&content, "Changes").unwrap_or_default();
        let c = lines
            .iter()
            .filter(|l| l.starts_with("- created [["))
            .count();
        let u = lines
            .iter()
            .filter(|l| l.starts_with("- updated [["))
            .count();
        if c + u == 0 {
            continue;
        }
        created += c;
        updated += u;
        span = Some((span.map_or(date, |(first, _)| first), date));
    }
    let link = |d: NaiveDate| config::wikilink(&p.root, &log_path(p, d));
    let done = log_dates(p);
    let last = done.last().copied();
    let mut line = match (span, last) {
        (Some((first, last)), _) => {
            let when = if first == last {
                format!("{last}")
            } else {
                format!("{first} to {last}")
            };
            format!(
                "- Knowledge: {created} new, {updated} updated ({when}) [[{}]]",
                link(last)
            )
        }
        (None, Some(d)) => format!("- Knowledge: nothing new (last compiled [[{}]])", link(d)),
        (None, None) => return "- Knowledge: nothing compiled yet\n".to_string(),
    };
    // What the engine still owes and how far the pages drifted, each only when it is not zero.
    let floor = live_floor(p, &done);
    let owed = owed_days(&done, floor, today).len();
    if owed > 0 {
        line.push_str(&format!("; pending: {owed} day(s)"));
    }
    let behind = backfill_days(p, &done, floor).len();
    if behind > 0 {
        line.push_str(&format!("; backfill: {behind} day(s) left"));
    }
    match knowledge_lint::lint(p, &List::default()) {
        Ok(r) if r.total() > 0 => {
            line.push_str(&format!("; drift: {} (`notes knowledge lint`)", r.total()))
        }
        Ok(_) => {}
        Err(_) => line.push_str("; drift: lint failed (`notes knowledge lint`)"),
    }
    line.push('\n');
    line
}

/// The date of the newest knowledge log a note links (`[[.../_log/YYYY/MM/YYYY-MM-DD]]`).
fn newest_linked_log(note: &str) -> Option<NaiveDate> {
    note.split("[[")
        .skip(1)
        .filter_map(|r| r.split("]]").next())
        .filter(|t| t.contains(&format!("{LOG_DIR}/")))
        .filter_map(|t| NaiveDate::parse_from_str(t.rsplit('/').next()?, "%Y-%m-%d").ok())
        .max()
}

/// Every date with a log under `knowledge/_log/YYYY/MM/` (`_log/originals/` is not a year).
fn log_dates(p: &Profile) -> BTreeSet<NaiveDate> {
    let mut out = BTreeSet::new();
    let Ok(years) = fs::read_dir(p.knowledge.join(LOG_DIR)) else {
        return out;
    };
    let year = |e: &fs::DirEntry| {
        let n = e.file_name().to_string_lossy().into_owned();
        n.len() == 4 && n.chars().all(|c| c.is_ascii_digit())
    };
    for y in years.flatten().filter(year) {
        for m in fs::read_dir(y.path()).into_iter().flatten().flatten() {
            for f in fs::read_dir(m.path()).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                if let Some(Ok(d)) = name
                    .strip_suffix(".md")
                    .map(|stem| NaiveDate::parse_from_str(stem, "%Y-%m-%d"))
                {
                    out.insert(d);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
