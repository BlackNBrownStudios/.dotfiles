//! `notes find --eval`: the eval cases scored against the ranking, and the floor in the eval
//! file that `notes doctor` holds the engine to.

use super::docs::{load, Doc, Roots};
use super::query::{parse_query, tokenize};
use super::rank::{aliases_path, expand, load_aliases, rank, Hit};
use crate::config::Profile;
use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// How deep `--eval` looks for an expected note before calling it a miss.
const EVAL_DEPTH: usize = 50;

/// One eval case: a query and the notes that should answer it (vault-relative path suffixes,
/// `.md` optional), or none, meaning no note should match every word.
pub(super) struct Case {
    query: String,
    expect: Vec<String>,
}

pub(super) fn read_cases(path: &Path) -> Result<Vec<Case>> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() || line == "#" || line.starts_with("# ") {
            continue;
        }
        let (q, e) = line.split_once('\t').unwrap_or((line, "-"));
        let expect = if e.trim() == "-" {
            Vec::new()
        } else {
            e.split(';')
                .map(|s| s.trim().trim_end_matches(".md").to_string())
                .filter(|s| !s.is_empty())
                .collect()
        };
        out.push(Case {
            query: q.trim().to_string(),
            expect,
        });
    }
    Ok(out)
}

/// Eval result, also what `notes doctor` reads.
pub struct EvalScore {
    pub cases: usize,
    pub recall1: f64,
    pub recall5: f64,
    pub mrr: f64,
    pub negatives: usize,
    pub negatives_ok: usize,
    pub misses: Vec<String>,
    pub millis_per_query: f64,
}

pub fn eval(p: &Profile, file: &Path) -> Result<EvalScore> {
    let cases = read_cases(file)?;
    let t0 = std::time::Instant::now();
    let docs = load(&p.search_dirs, &Roots::of(p));
    let load_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let aliases = load_aliases(&aliases_path(p))?;
    let root = &p.vault;
    let (mut r1, mut r5, mut rr, mut pos, mut neg, mut neg_ok) =
        (0usize, 0usize, 0.0, 0usize, 0usize, 0usize);
    let mut misses = Vec::new();
    let t1 = std::time::Instant::now();
    for c in &cases {
        let hits = rank(&docs, &parse_query(&c.query), &aliases, EVAL_DEPTH);
        if c.expect.is_empty() {
            neg += 1;
            match negative_match(&docs, &c.query, &aliases, &hits) {
                None => neg_ok += 1,
                Some(h) => misses.push(format!(
                    "NEG  {}  matched {}",
                    c.query,
                    h.path.strip_prefix(root).unwrap_or(&h.path).display()
                )),
            }
            continue;
        }
        pos += 1;
        let rank_of = hits.iter().position(|h| {
            let rel = h
                .path
                .strip_prefix(root)
                .unwrap_or(&h.path)
                .with_extension("");
            let rel = rel.to_string_lossy();
            c.expect
                .iter()
                .any(|e| rel == e.as_str() || rel.ends_with(&format!("/{e}")))
        });
        match rank_of {
            Some(0) => {
                r1 += 1;
                r5 += 1;
                rr += 1.0;
            }
            Some(i) => {
                if i < 5 {
                    r5 += 1;
                } else {
                    misses.push(format!("RANK {}  {}  at {}", c.query, c.expect[0], i + 1));
                }
                rr += 1.0 / (i + 1) as f64;
            }
            None => misses.push(format!("MISS {}  {}", c.query, c.expect[0])),
        }
        if rank_of.is_some_and(|i| i >= 5) || rank_of.is_none() {
            if let Some(top) = hits.first() {
                let last = misses.pop().unwrap_or_default();
                misses.push(format!(
                    "{last}  (top: {})",
                    top.path.strip_prefix(root).unwrap_or(&top.path).display()
                ));
            }
        }
    }
    let query_ms = t1.elapsed().as_secs_f64() * 1000.0 / cases.len().max(1) as f64;
    let pf = pos.max(1) as f64;
    Ok(EvalScore {
        cases: cases.len(),
        recall1: r1 as f64 / pf,
        recall5: r5 as f64 / pf,
        mrr: rr / pf,
        negatives: neg,
        negatives_ok: neg_ok,
        misses,
        millis_per_query: load_ms + query_ms,
    })
}

/// The hit that fails a negative case: one holding every query word inside one paragraph.
fn negative_match<'a>(
    docs: &[Doc],
    query: &str,
    aliases: &HashMap<String, Vec<String>>,
    hits: &'a [Hit],
) -> Option<&'a Hit> {
    let q = parse_query(query);
    let terms = expand(&q.words, &q.joins, docs, aliases);
    hits.iter()
        .find(|h| h.coverage >= 1.0 && stated_together(docs, &h.path, &terms))
}

/// Whether one paragraph or list item of the page at `path` holds a term of every query word.
/// A negative case is matched only so: as the vault grows, a long page holds every word of an
/// unrelated query somewhere ("kafka" in a skills list, "grouping" 200 lines on, three rows of
/// a sheet), which is not coverage.
pub(super) fn stated_together(docs: &[Doc], path: &Path, terms: &[Vec<(String, f64)>]) -> bool {
    docs.iter().filter(|d| d.path == path).any(|d| {
        blocks(&d.content).iter().any(|block| {
            let toks: HashSet<String> = tokenize(block).into_iter().collect();
            terms
                .iter()
                .all(|g| g.iter().any(|(t, _)| toks.contains(t)))
        })
    })
}

/// `content` cut into paragraphs: a blank line ends one, and a heading or a list item starts
/// one, so each row of a sheet is its own; a wrapped line stays with the line before it.
fn blocks(content: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in content.lines() {
        let t = line.trim_start();
        let item = t.starts_with('#')
            || ["- ", "* ", "+ "].iter().any(|m| t.starts_with(m))
            || t.split_once(". ")
                .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if t.is_empty() {
            open = false;
            continue;
        }
        match out.last_mut() {
            Some(last) if open && !item => {
                last.push('\n');
                last.push_str(line);
            }
            _ => out.push(line.to_string()),
        }
        open = true;
    }
    out
}

/// The eval file's own floor, a comment line such as `# floor: recall5=0.90 ms=400`: the
/// score `notes doctor` holds the engine to. Kept beside the cases it scores, so raising the
/// bar after a tuning pass is one edit to the data.
#[derive(Default, Debug, PartialEq)]
pub struct Floor {
    pub recall5: Option<f64>,
    pub ms: Option<f64>,
}

pub fn read_floor(path: &Path) -> Floor {
    let mut f = Floor::default();
    let Ok(text) = fs::read_to_string(path) else {
        return f;
    };
    for line in text.lines() {
        let Some(rest) = line
            .strip_prefix('#')
            .map(str::trim)
            .and_then(|l| l.strip_prefix("floor:"))
        else {
            continue;
        };
        for kv in rest.split_whitespace() {
            match kv.split_once('=') {
                Some(("recall5", v)) => f.recall5 = v.parse().ok(),
                Some(("ms", v)) => f.ms = v.parse().ok(),
                _ => {}
            }
        }
    }
    f
}

pub fn eval_path(p: &Profile) -> PathBuf {
    p.vault.join(".search/eval.tsv")
}

pub fn run_eval(p: &Profile, file: &Path) -> Result<()> {
    let s = eval(p, file)?;
    for m in &s.misses {
        println!("{m}");
    }
    println!(
        "cases {}  recall@1 {:.1}%  recall@5 {:.1}%  mrr {:.3}  negatives {}/{}  {:.0} ms per lookup",
        s.cases,
        s.recall1 * 100.0,
        s.recall5 * 100.0,
        s.mrr,
        s.negatives_ok,
        s.negatives,
        s.millis_per_query
    );
    Ok(())
}
