//! Ranking: BM25F over the docs' fields times coverage squared, with alias, prefix and typo
//! expansion of the query words, and the line and snippet each hit shows.

use super::docs::{Doc, Fx};
use super::query::{stem, tokenize, Query};
use crate::config::Profile;
use crate::md;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

const K1: f64 = 1.2;

const B: f64 = 0.75;

/// Weight of a word reached through an alias group, a prefix or a typo fix, against 1.0 for
/// the word as typed.
const W_ALIAS: f64 = 0.6;

const W_PREFIX: f64 = 0.7;

const W_TYPO: f64 = 0.8;

/// How many vocabulary words a half-typed word may expand to (most common first).
// limit(size): the words one search term reads; no work waits on it
const MAX_PREFIX: usize = 8;

/// A compiled knowledge article outranks a raw journal or lab note on the same words.
const KNOWLEDGE_BOOST: f64 = 1.25;

pub(super) const PHRASE_BOOST: f64 = 1.5;

/// Longest snippet printed per hit.
// limit(size): one printed line per hit; no work waits on it
const SNIPPET_MAX: usize = 160;

/// Synonym groups from `<vault>/.search/aliases.toml`: `groups = [["oauth", "sso"], ...]`.
#[derive(Deserialize, Default)]
struct AliasFile {
    #[serde(default)]
    groups: Vec<Vec<String>>,
}

pub fn aliases_path(p: &Profile) -> PathBuf {
    p.vault.join(".search/aliases.toml")
}

pub(super) fn load_aliases(path: &Path) -> Result<HashMap<String, Vec<String>>> {
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    let Ok(text) = fs::read_to_string(path) else {
        return Ok(map);
    };
    let f: AliasFile =
        toml::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
    for g in f.groups {
        let words: Vec<String> = g.iter().flat_map(|w| tokenize(w)).collect();
        for w in &words {
            let e = map.entry(w.clone()).or_default();
            e.extend(words.iter().filter(|o| *o != w).cloned());
        }
    }
    Ok(map)
}

/// Optimal-string-alignment distance (an adjacent swap like "secruity" is one edit),
/// bounded: None once every cell in a row passes `max`.
pub(super) fn edit_distance(a: &str, b: &str, max: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let mut prev2: Vec<usize> = vec![0; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                cur[j] = cur[j].min(prev2[j - 2] + 1);
            }
        }
        if cur.iter().min().is_some_and(|m| *m > max) {
            return None;
        }
        prev2 = std::mem::replace(&mut prev, cur);
    }
    (prev[b.len()] <= max).then_some(prev[b.len()])
}

/// Each query word -> the (term, weight) list it scores with.
pub(super) fn expand(
    words: &[String],
    joins: &[(String, String)],
    docs: &[Doc],
    aliases: &HashMap<String, Vec<String>>,
) -> Vec<Vec<(String, f64)>> {
    let present = |w: &str| docs.iter().any(|d| d.tf.contains_key(w));
    let missing: Vec<bool> = words.iter().map(|w| !present(w)).collect();
    // The whole vocabulary (term -> doc count) is built only when a word needs a prefix or
    // typo fallback: it is the costly part of a lookup.
    // Fallback candidates share the missing word's first letter: a typo or a half-typed word
    // nearly always keeps it, and the filter skips most of the vocabulary.
    let firsts: HashSet<char> = words
        .iter()
        .zip(&missing)
        .filter(|(_, m)| **m)
        .filter_map(|(w, _)| w.chars().next())
        .collect();
    // A count is of pages, as in `rank`: the last path a term was counted for skips a second
    // section of the same page (`load` keeps a page's sections adjacent).
    let mut seen: HashMap<&str, (usize, &Path), std::hash::BuildHasherDefault<Fx>> =
        HashMap::default();
    if !firsts.is_empty() {
        for d in docs {
            for t in d.tf.keys() {
                if t.chars().next().is_some_and(|c| firsts.contains(&c)) {
                    let e = seen.entry(t.as_str()).or_insert((0, Path::new("")));
                    if e.1 != d.path.as_path() {
                        *e = (e.0 + 1, d.path.as_path());
                    }
                }
            }
        }
    }
    let df: HashMap<&str, usize, std::hash::BuildHasherDefault<Fx>> =
        seen.into_iter().map(|(t, (c, _))| (t, c)).collect();
    words
        .iter()
        .map(|w| {
            let mut terms = vec![(w.clone(), 1.0)];
            if let Some(al) = aliases.get(w) {
                terms.extend(al.iter().map(|a| (a.clone(), W_ALIAS)));
            }
            for (_, joined) in joins.iter().filter(|(jw, j)| jw == w && present(j)) {
                terms.push((joined.clone(), 1.0));
            }
            if !present(w) {
                let mut pre: Vec<(&str, usize)> = if w.chars().count() >= 3 {
                    df.iter()
                        .filter(|(t, _)| t.starts_with(w.as_str()) && t.len() > w.len())
                        .map(|(t, n)| (*t, *n))
                        .collect()
                } else {
                    Vec::new()
                };
                if !pre.is_empty() {
                    pre.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
                    terms.extend(
                        pre.iter()
                            .take(MAX_PREFIX)
                            .map(|(t, _)| (t.to_string(), W_PREFIX)),
                    );
                } else if w.chars().count() >= 5 {
                    // Under five letters a word sits one edit from too many others (`raft` and
                    // `pkce` each found an unrelated note), so a short unknown word gets no fuzz.
                    let max = if w.chars().count() <= 6 { 1 } else { 2 };
                    let best = df
                        .iter()
                        .filter_map(|(t, n)| {
                            edit_distance(w, t, max).map(|d| (d, std::cmp::Reverse(*n), *t))
                        })
                        .min();
                    if let Some((_, _, t)) = best {
                        terms.push((t.to_string(), W_TYPO));
                        if let Some(al) = aliases.get(t) {
                            terms.extend(al.iter().map(|a| (a.clone(), W_ALIAS * W_TYPO)));
                        }
                    }
                }
            }
            terms
        })
        .collect()
}

#[derive(Serialize, Debug, Clone)]
pub struct Hit {
    pub path: PathBuf,
    pub line: usize,
    pub score: f64,
    /// Share of query words this note matched, 0..=1.
    pub coverage: f64,
    pub title: String,
    pub snippet: String,
}

/// The line that carries the most distinct query terms (earliest wins), skipping frontmatter.
fn best_line(content: &str, terms: &[Vec<(String, f64)>], skip_tasks: bool) -> (usize, String) {
    let want: Vec<HashSet<&str>> = terms
        .iter()
        .map(|ts| ts.iter().map(|(t, _)| t.as_str()).collect())
        .collect();
    let skip = if let Some(rest) = content.strip_prefix("---\n") {
        rest.find("\n---")
            .map_or(0, |e| content[..e + 4].lines().count() + 1)
    } else {
        0
    };
    let mut best = (0usize, 0usize, String::new());
    for (i, line) in content.lines().enumerate().skip(skip) {
        if skip_tasks && md::is_task(line) {
            continue;
        }
        let toks: HashSet<String> = tokenize(line).into_iter().collect();
        let n = want
            .iter()
            .filter(|w| w.iter().any(|t| toks.contains(*t)))
            .count();
        if n > best.0 {
            best = (n, i + 1, line.trim().to_string());
        }
    }
    if best.1 == 0 {
        let first = content
            .lines()
            .enumerate()
            .skip(skip)
            .find(|(_, l)| !l.trim().is_empty())
            .map_or((1, String::new()), |(i, l)| (i + 1, l.trim().to_string()));
        return first;
    }
    (best.1, best.2)
}

fn snip(s: &str) -> String {
    let s = s.replace('\t', " ");
    if s.chars().count() <= SNIPPET_MAX {
        return s;
    }
    let cut: String = s.chars().take(SNIPPET_MAX - 3).collect();
    format!("{cut}...")
}

/// Rank `docs` for `q`, best first, at most `limit` hits (the snippet is the costly part, so
/// only kept hits get one). Pure over its inputs, so tests drive it with a fixture vault.
pub(super) fn rank(
    docs: &[Doc],
    q: &Query,
    aliases: &HashMap<String, Vec<String>>,
    limit: usize,
) -> Vec<Hit> {
    let avg = docs.iter().map(|d| d.len).sum::<f64>() / docs.len().max(1) as f64;
    if q.words.is_empty() && q.tags.is_empty() {
        return Vec::new();
    }
    let terms = expand(&q.words, &q.joins, docs, aliases);
    let (n, df) = doc_freq(docs, &terms);
    let scored = score_docs(docs, q, &terms, &df, n, avg);
    let mut hits = page_scores(scored, q, terms.len());
    hits.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.0.path.cmp(&b.0.path))
    });
    // Fold a page's sections back to one hit: the best one, which sorts first.
    let mut seen: HashSet<&Path> = HashSet::new();
    hits.retain(|h| seen.insert(h.0.path.as_path()));
    hits.truncate(limit);
    hits.into_iter()
        .map(|(d, score, coverage)| {
            let (line, text) = best_line(&d.content, &terms, d.sheet);
            Hit {
                path: d.path.clone(),
                line: d.first_line + line,
                score: (score * 1000.0).round() / 1000.0,
                coverage,
                title: d.title.clone(),
                snippet: snip(&text),
            }
        })
        .collect()
}

/// The page count and each term's document frequency, both counted in pages.
fn doc_freq<'t>(docs: &[Doc], terms: &'t [Vec<(String, f64)>]) -> (f64, HashMap<&'t str, usize>) {
    // Document frequency counts pages: a page split in twenty does not make its own title
    // words look common.
    let pages = |has: &dyn Fn(&Doc) -> bool| {
        docs.iter()
            .filter(|d| has(d))
            .map(|d| d.path.as_path())
            .collect::<HashSet<_>>()
            .len()
    };
    let n = pages(&|_| true).max(1) as f64;
    let mut df: HashMap<&str, usize> = HashMap::new();
    for (t, _) in terms.iter().flatten() {
        df.insert(t.as_str(), pages(&|d| d.tf.contains_key(t)));
    }
    (n, df)
}

/// Each Doc the query keeps, with its BM25 score and which term groups it matched.
fn score_docs<'d>(
    docs: &'d [Doc],
    q: &Query,
    terms: &[Vec<(String, f64)>],
    df: &HashMap<&str, usize>,
    n: f64,
    avg: f64,
) -> Vec<(&'d Doc, f64, Vec<bool>)> {
    // `-word` drops the page that has it anywhere, not only the section it is in.
    let excluded: HashSet<&Path> = docs
        .iter()
        .filter(|d| q.exclude.iter().any(|t| d.tf.contains_key(t)))
        .map(|d| d.path.as_path())
        .collect();

    // Score each Doc; coverage and the phrase bonus are then taken per page, so a query whose
    // words sit in different sections of one page still covers that page.
    let mut scored: Vec<(&Doc, f64, Vec<bool>)> = Vec::new();
    for d in docs {
        if !q
            .tags
            .iter()
            .all(|t| d.tags.contains(t) || d.dirs.contains(&stem(t)))
        {
            continue;
        }
        if excluded.contains(d.path.as_path()) {
            continue;
        }
        let norm = K1 * (1.0 - B + B * d.len / avg.max(1.0));
        let (mut score, got) = score_doc(d, terms, df, n, norm);
        if terms.is_empty() {
            score = 1.0; // a tags-only query lists every tagged note
        } else if !got.contains(&true) {
            continue;
        }
        scored.push((d, score, got));
    }
    scored
}

/// One Doc's BM25 score: the best term of each group, summed, and the groups it matched.
fn score_doc(
    d: &Doc,
    terms: &[Vec<(String, f64)>],
    df: &HashMap<&str, usize>,
    n: f64,
    norm: f64,
) -> (f64, Vec<bool>) {
    let mut score = 0.0;
    let mut got = vec![false; terms.len()];
    for (gi, group) in terms.iter().enumerate() {
        let mut best = 0.0f64;
        for (t, w) in group {
            let Some(&tf) = d.tf.get(t) else { continue };
            let dfi = *df.get(t.as_str()).unwrap_or(&0) as f64;
            let idf = (1.0 + (n - dfi + 0.5) / (dfi + 0.5)).ln();
            best = best.max(w * idf * tf * (K1 + 1.0) / (tf + norm));
        }
        if best > 0.0 {
            got[gi] = true;
            score += best;
        }
    }
    (score, got)
}

/// The scored Docs with page coverage, the phrase bonus and the knowledge boost applied, as
/// (doc, score, coverage).
fn page_scores<'d>(
    scored: Vec<(&'d Doc, f64, Vec<bool>)>,
    q: &Query,
    nterms: usize,
) -> Vec<(&'d Doc, f64, f64)> {
    let mut page_got: HashMap<&Path, Vec<bool>> = HashMap::new();
    let mut phrased: HashSet<&Path> = HashSet::new();
    for (d, _, got) in &scored {
        let all = page_got
            .entry(d.path.as_path())
            .or_insert_with(|| vec![false; nterms]);
        all.iter_mut().zip(got).for_each(|(a, g)| *a |= g);
        if !q.phrases.is_empty() && !phrased.contains(d.path.as_path()) && {
            let lower = d.content.to_lowercase();
            q.phrases.iter().any(|p| lower.contains(p.as_str()))
        } {
            phrased.insert(d.path.as_path());
        }
    }
    let mut hits = Vec::new();
    for (d, mut score, _) in scored {
        let coverage = if nterms == 0 {
            1.0
        } else {
            let all = &page_got[d.path.as_path()];
            all.iter().filter(|g| **g).count() as f64 / nterms as f64
        };
        score *= coverage * coverage;
        if phrased.contains(d.path.as_path()) {
            score *= PHRASE_BOOST;
        }
        if d.knowledge {
            score *= KNOWLEDGE_BOOST;
        }
        hits.push((d, score, coverage));
    }
    hits
}
