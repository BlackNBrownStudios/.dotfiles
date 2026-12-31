//! The notes a search reads: every file under the search roots, parsed into weighted term
//! counts, a long knowledge page cut into one doc per `## ` section.

use super::query::{for_each_token, tokenize};
use crate::config::Profile;
use crate::headings::headings;
use crate::index::extract_tags;
use crate::md;
use crate::tags::collect_md;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Directory names under a search root that hold machine-written logs, release notes or task
/// boards rather than knowledge: `_log` is the knowledge engine's diary, `versions` and
/// `agent` are lab release and agent notes (the largest files in lab/, and all rows).
const SKIP_DIRS: [&str; 3] = ["_log", "versions", "agent"];

/// Field weights for BM25F. Title, tags and path name the topic; the body only mentions it.
const W_TITLE: f64 = 3.0;

const W_TAGS: f64 = 3.0;

const W_PATH: f64 = 2.0;

const W_SUMMARY: f64 = 2.0;

const W_HEADING: f64 = 2.0;

const W_BODY: f64 = 1.0;

/// A knowledge page with more body words than this is scored per `## ` section, so one
/// section that answers the query is not diluted by a long merged page's other sections.
const SECTION_MIN_WORDS: usize = 1000;

/// FxHash (the rustc hasher): the scan hashes every token of the vault, and std's SipHash,
/// built to resist hash flooding from untrusted keys, was half the CPU of a lookup.
#[derive(Default, Clone, Copy)]
pub(super) struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut b = [0u8; 8];
            b[..chunk.len()].copy_from_slice(chunk);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(b))
                .wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
        }
    }
    fn write_u8(&mut self, i: u8) {
        self.0 = (self.0.rotate_left(5) ^ u64::from(i)).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

pub(super) type TermMap = HashMap<String, f64, std::hash::BuildHasherDefault<Fx>>;

/// One searchable note: per-term weighted frequency, length, and what a hit prints.
pub(super) struct Doc {
    pub(super) path: PathBuf,
    pub(super) title: String,
    pub(super) tags: HashSet<String>,
    /// term -> field-weighted term frequency
    pub(super) tf: TermMap,
    pub(super) len: f64,
    pub(super) knowledge: bool,
    /// Under the lab tree, where task rows are project sheets and boards, not notes.
    pub(super) sheet: bool,
    /// Folder names on the path, stemmed: `#interview` also matches a note under `interviews/`.
    pub(super) dirs: HashSet<String>,
    /// The page, or for a section Doc that section's text.
    pub(super) content: String,
    /// Lines of the file before `content`: 0 for a whole page, else its heading's index.
    pub(super) first_line: usize,
}

pub(crate) fn front_matter(content: &str) -> (&str, &str) {
    if let Some(body) = content.strip_prefix("---\n") {
        if let Some(end) = body.find("\n---") {
            let after = &body[end + 4..];
            let after = after.strip_prefix('\n').unwrap_or(after);
            return (&body[..end], after);
        }
    }
    ("", content)
}

fn add(tf: &mut TermMap, text: &str, w: f64) -> usize {
    let mut n = 0;
    for_each_token(text, |t| {
        n += 1;
        match tf.get_mut(t) {
            Some(v) => *v += w,
            None => {
                tf.insert(t.to_string(), w);
            }
        }
    });
    n
}

/// The `## ` section starts of a page, as (line index, byte offset) pairs, outside code fences
/// and after the front matter. A page with fewer than two gets none: it is scored whole.
pub(super) fn sections(content: &str, body_at: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = headings(content, body_at)
        .iter()
        .filter(|h| h.level == 2)
        .map(|h| (h.line, h.at))
        .collect();
    if out.len() < 2 {
        out.clear();
    }
    out
}

/// One Doc per page, or for a long knowledge page one per `## ` section (the text before the
/// first heading is a section too). Each section Doc carries the page's title, tags, path and
/// summary, so a query naming the page still lands on every part of it; `rank` folds the
/// parts back to one hit per path.
pub(super) fn parse_docs(path: &Path, content: &str, roots: &Roots) -> Vec<Doc> {
    let (fm, body) = front_matter(content);
    let mut tf = TermMap::default();
    let mut len = 0usize;
    let title = doc_title(fm, body, path);
    len += add(&mut tf, &title, W_TITLE);
    let tags = doc_tags(content, body);
    for t in &tags {
        len += add(&mut tf, t, W_TAGS);
    }
    // Relative to the vault, so path words and `#folder` filters never see the home dir; a
    // note outside the vault (a custom search dir) scores by its file name alone.
    let rel = path
        .strip_prefix(&roots.vault)
        .unwrap_or_else(|_| Path::new(path.file_name().unwrap_or_default()));
    len += add(&mut tf, &rel.with_extension("").to_string_lossy(), W_PATH);
    for key in ["summary", "description"] {
        if let Some(s) = md::parse_yaml_scalar(fm, key) {
            len += add(&mut tf, &s, W_SUMMARY);
        }
    }
    let knowledge = path.starts_with(&roots.knowledge);
    let dirs: HashSet<String> = rel
        .parent()
        .map(|d| tokenize(&d.to_string_lossy()).into_iter().collect())
        .unwrap_or_default();
    let page = Doc {
        path: path.to_path_buf(),
        title,
        tags,
        tf,
        len: 0.0,
        knowledge,
        sheet: path.starts_with(&roots.sheets),
        dirs,
        content: String::new(),
        first_line: 0,
    };
    let body_at = content.len() - body.len();
    section_cuts(content, body, body_at, knowledge)
        .into_iter()
        .map(|cut| section_doc(&page, len, content, body_at, cut))
        .collect()
}

/// The page title: the front matter's, else the first `# ` heading, else the file stem.
fn doc_title(fm: &str, body: &str, path: &Path) -> String {
    md::parse_yaml_scalar(fm, "title")
        .or_else(|| {
            body.lines()
                .find_map(|l| l.strip_prefix("# ").map(|t| t.trim().to_string()))
        })
        .unwrap_or_else(|| {
            path.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string()
        })
}

/// The page's tags, lowercased: front matter tags plus every hashtag in the body.
fn doc_tags(content: &str, body: &str) -> HashSet<String> {
    let mut tags: HashSet<String> = extract_tags(content)
        .into_iter()
        .map(|t| t.to_lowercase())
        .collect();
    for line in body.lines().filter(|l| l.contains('#')) {
        for t in md::find_hashtags(line) {
            tags.insert(t);
        }
    }
    tags
}

/// The parts a page is scored in, as (first line, from byte, to byte): one for a short page,
/// one per `## ` section for a long knowledge page.
fn section_cuts(
    content: &str,
    body: &str,
    body_at: usize,
    knowledge: bool,
) -> Vec<(usize, usize, usize)> {
    let mut cuts = if knowledge {
        let mut words = 0usize;
        for_each_token(body, |_| words += 1);
        if words > SECTION_MIN_WORDS {
            sections(content, body_at)
        } else {
            Vec::new()
        }
    } else {
        Vec::new()
    };
    // The part before the first heading starts at the top, front matter and all, so its
    // line numbers are the file's.
    if cuts.first().is_none_or(|c| c.1 > body_at) {
        cuts.insert(0, (0, 0));
    }
    let ends: Vec<usize> = cuts
        .iter()
        .skip(1)
        .map(|c| c.1)
        .chain([content.len()])
        .collect();
    cuts.iter()
        .zip(ends)
        .map(|(&(line, from), to)| (line, from, to))
        .collect()
}

/// The Doc for one part of `page`: the page's fields plus that part's text and terms.
fn section_doc(
    page: &Doc,
    page_len: usize,
    content: &str,
    body_at: usize,
    (line, from, to): (usize, usize, usize),
) -> Doc {
    let part = &content[from..to];
    let text = if from == 0 {
        &content[body_at..to]
    } else {
        part
    };
    let (mut tf, mut len) = (page.tf.clone(), page_len);
    for line in text.lines() {
        let t = line.trim_start();
        // A task row on a lab sheet is a to-do, not knowledge: the boards are
        // thousands of them, and counted they bury the prose. Elsewhere a checklist
        // is how a note was written (interview notes are often all `- [ ]` rows), so
        // it counts.
        if page.sheet && md::is_task(t) {
            continue;
        }
        let w = if t.starts_with('#') && t.trim_start_matches('#').starts_with(' ') {
            W_HEADING
        } else {
            W_BODY
        };
        len += add(&mut tf, t, w);
    }
    Doc {
        path: page.path.clone(),
        title: page.title.clone(),
        tags: page.tags.clone(),
        tf,
        len: len as f64,
        knowledge: page.knowledge,
        sheet: page.sheet,
        dirs: page.dirs.clone(),
        content: part.to_string(),
        first_line: line,
    }
}

/// Every `.md` under the search dirs, minus [`SKIP_DIRS`] and hidden dirs, each read once. Under
/// `knowledge` only the diary is skipped: there `agent` and `versions` are topics like any other.
pub(crate) fn files(dirs: &[PathBuf], knowledge: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in dirs {
        let mut found = Vec::new();
        collect_md(d, &mut found);
        // Only the part below the search dir counts: a root that itself sits under a dir
        // named `agent` or `versions` must not lose every note.
        found.retain(|p| {
            let compiled = p.starts_with(knowledge);
            !p.strip_prefix(d).unwrap_or(p).components().any(|c| {
                c.as_os_str()
                    .to_str()
                    .is_some_and(|s| SKIP_DIRS.contains(&s) && (!compiled || s == "_log"))
            })
        });
        out.append(&mut found);
    }
    out.sort();
    out.dedup();
    out
}

/// The trees a note's place is judged by: the vault (paths are shown and tokenized relative
/// to it), knowledge/ (boosted) and lab/, the project sheets (task rows skipped).
pub(super) struct Roots {
    pub(super) vault: PathBuf,
    pub(super) knowledge: PathBuf,
    pub(super) sheets: PathBuf,
}

impl Roots {
    pub(super) fn of(p: &Profile) -> Self {
        Roots {
            vault: p.vault.clone(),
            knowledge: p.knowledge.clone(),
            sheets: p.vault.join("lab"),
        }
    }
}

/// Parse every file across the machine's cores (std threads, no crate). Workers pull the
/// next file from a shared counter, so one thread never gets every big file.
pub(super) fn load(dirs: &[PathBuf], roots: &Roots) -> Vec<Doc> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let paths = files(dirs, &roots.knowledge);
    let next = AtomicUsize::new(0);
    let n = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    std::thread::scope(|s| {
        let handles: Vec<_> = (0..n)
            .map(|_| {
                s.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(p) = paths.get(i) else { break };
                        if let Ok(c) = fs::read_to_string(p) {
                            out.extend(parse_docs(p, &c, roots));
                        }
                    }
                    out
                })
            })
            .collect();
        let mut docs: Vec<Doc> = handles
            .into_iter()
            // A worker that panicked would otherwise drop its share of the vault silently.
            .flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect();
        docs.sort_by(|a, b| a.path.cmp(&b.path));
        docs
    })
}
