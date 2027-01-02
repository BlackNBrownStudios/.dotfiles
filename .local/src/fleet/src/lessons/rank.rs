//! pick and dup: the lessons that fit a piece of work (BM25), and the bullet a memory file restates
//! (TF-IDF cosine). Both share one tokenizer.

use super::{chains, cut, find, lines, Doc, SHOWN};
use std::collections::HashMap;

/// Plain English fillers plus the words every work query carries.
const STOP: &[&str] = &[
    "this", "that", "with", "from", "into", "when", "then", "than", "only", "have", "does", "each",
    "what", "which", "their", "there", "they", "will", "would", "should", "could", "about",
    "after", "before", "every", "instead", "also", "been", "were", "being", "make", "made", "more",
    "most", "must", "need", "over", "some", "such", "them", "these", "those", "under", "until",
    "upon", "very", "your", "just", "like", "same", "other", "where", "while", "last", "first",
    "next", "phase", "plan", "task", "item", "file", "files", "work", "using", "used", "uses",
    "true", "false", "none", "feat", "chore", "docs", "refactor", "main", "master", "again",
    "because", "between", "done", "much", "still", "through", "without", "never", "since",
];
/// The distinct query terms pick scores on.
const QUERY_TERMS: usize = 12; // mechanism: a prompt's lead words, not its whole text
/// The used terms the header names.
const SHOWN_TERMS: usize = 6; // mechanism: one header line

/// Lowercase words of 4+ chars, plurals folded ("lessons" -> "lesson"), no number, no stopword.
pub(crate) fn toks(s: &[u8]) -> Vec<String> {
    let low: Vec<u8> = s.iter().map(u8::to_ascii_lowercase).collect();
    let mut out = Vec::new();
    for w in low.split(|b| !b.is_ascii_lowercase() && !b.is_ascii_digit()) {
        let mut t = w;
        if [&b"ches"[..], b"shes", b"xes", b"sses"]
            .iter()
            .any(|e| t.ends_with(e))
        {
            t = &t[..t.len() - 2];
        } else if t.len() > 4 && t.ends_with(b"s") {
            t = &t[..t.len() - 1];
        }
        let t = String::from_utf8_lossy(t);
        if t.len() >= 4 && !t.bytes().all(|b| b.is_ascii_digit()) && !STOP.contains(&&*t) {
            out.push(t.into_owned());
        }
    }
    out
}

/// `term` in `text` at a word start: `(^|[^a-z0-9])term`.
fn has_word(text: &[u8], term: &[u8]) -> bool {
    let mut at = 0;
    while let Some(i) = find(&text[at..], term).map(|i| at + i) {
        if i == 0 || !(text[i - 1].is_ascii_lowercase() || text[i - 1].is_ascii_digit()) {
            return true;
        }
        at = i + 1;
    }
    false
}

/// How pick runs: `want` lessons, `only` the matched ones, `mint` the most terms a match needs.
pub(crate) struct Pick {
    pub want: f64,
    pub only: bool,
    pub mint: u64,
}

/// The query's distinct words, the first QUERY_TERMS of them.
fn query_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for t in toks(query.as_bytes()) {
        if !terms.contains(&t) {
            terms.push(t);
            if terms.len() == QUERY_TERMS {
                break;
            }
        }
    }
    terms
}

/// Each lesson's hit on each term (2 in its first line, 1 elsewhere, 0 none) and each term's idf.
fn hits(doc: &Doc, terms: &[String]) -> (Vec<Vec<f64>>, Vec<f64>) {
    let n = doc.ls.len();
    let heads: Vec<Vec<u8>> = doc
        .ls
        .iter()
        .map(|l| l.title.to_ascii_lowercase())
        .collect();
    let mut hit = vec![vec![0.0f64; terms.len()]; n];
    let mut idf = vec![0.0; terms.len()];
    for (j, t) in terms.iter().enumerate() {
        let mut df = 0;
        for (r, l) in doc.ls.iter().enumerate() {
            if has_word(&l.text, t.as_bytes()) {
                hit[r][j] = if has_word(&heads[r], t.as_bytes()) {
                    2.0
                } else {
                    1.0
                };
                df += 1;
            }
        }
        idf[j] = if df > 0 {
            ((n + 1) as f64 / df as f64).ln()
        } else {
            0.0
        };
    }
    (hit, idf)
}

/// Each lesson's BM25 score, by its 1-based index; 0 for one sharing too few terms. A match shares
/// two of the query terms (one, for a one-term query; mint, for a query of more than mint terms):
/// one shared term is as often chance as topic, and so are two in a long prompt.
fn scores(doc: &Doc, hit: &[Vec<f64>], idf: &[f64], mint: u64) -> Vec<f64> {
    let (n, m) = (doc.ls.len(), idf.len() as u64);
    let avg = doc
        .ls
        .iter()
        .fold(0.0, |a, l| a + l.text.len() as f64 / n as f64);
    let need = if m < 2 {
        m
    } else if m > mint {
        mint
    } else {
        2
    };
    let mut sc = vec![0.0; n + 1];
    for (r, l) in doc.ls.iter().enumerate() {
        let norm = 1.2 * (0.25 + 0.75 * l.text.len() as f64 / avg);
        let mut s = 0.0;
        for (&h, &w) in hit[r].iter().zip(idf) {
            if h > 0.0 {
                s += w * h * 2.2 / (h + norm);
            }
        }
        let nh = hit[r].iter().filter(|&&h| h > 0.0).count() as u64;
        sc[r + 1] = if nh < need { 0.0 } else { s };
    }
    sc
}

/// The matched lessons, best first and newest on a tie, each scoring over 1 and at least half the
/// best, until `want`; `taken` marks them, and `used` the terms they matched on.
fn matches(
    sc: &[f64],
    hit: &[Vec<f64>],
    want: f64,
    taken: &mut [bool],
    used: &mut [bool],
) -> Vec<usize> {
    let best = sc.iter().copied().fold(0.0, f64::max);
    let mut order: Vec<usize> = Vec::new();
    while (order.len() as f64) < want {
        let mut top = 0;
        for r in (1..sc.len()).rev() {
            if !taken[r] && sc[r] > 1.0 && sc[r] >= best / 2.0 && (top == 0 || sc[r] > sc[top]) {
                top = r;
            }
        }
        if top == 0 {
            break;
        }
        taken[top] = true;
        order.push(top);
        for (u, &h) in used.iter_mut().zip(&hit[top - 1]) {
            *u |= h > 0.0;
        }
    }
    order
}

/// The digest's header line.
fn header(matched: usize, shown: usize, on: &[&str], only: bool) -> String {
    if matched == 0 {
        return format!("## Lessons (newest {shown}; nothing matched this work)\n");
    }
    let fill = if only {
        String::new()
    } else {
        format!("; {} newest", shown - matched)
    };
    format!(
        "## Lessons for this work ({matched} matched on: {}{fill})\n",
        on.join(", ")
    )
}

/// BM25 over the query's distinctive words, a word in a lesson's first line counting twice, so a long
/// multi-topic section does not outrank a lesson that is about the word. Ties go to the newer. A
/// lesson a supersedes marker names is never handed out. Empty when nothing is picked.
pub(crate) fn pick(doc: &Doc, query: &str, o: &Pick) -> Vec<u8> {
    let n = doc.ls.len();
    let mut taken = vec![false; n + 1];
    for (_, t) in chains(doc) {
        if t > 0 {
            taken[t] = true;
        }
    }
    let terms = query_terms(query);
    let (hit, idf) = hits(doc, &terms);
    let sc = scores(doc, &hit, &idf, o.mint);
    let mut used = vec![false; terms.len()];
    let mut order = matches(&sc, &hit, o.want, &mut taken, &mut used);
    let matched = order.len();
    if !o.only {
        for r in (1..=n).rev() {
            if (order.len() as f64) >= o.want {
                break;
            }
            if !taken[r] {
                taken[r] = true;
                order.push(r);
            }
        }
    }
    if order.is_empty() {
        return Vec::new();
    }
    let on: Vec<&str> = terms
        .iter()
        .zip(&used)
        .filter(|&(_, &u)| u)
        .map(|(t, _)| t.as_str())
        .take(SHOWN_TERMS)
        .collect();
    let mut out = header(matched, order.len(), &on, o.only).into_bytes();
    for r in order {
        out.extend(cut(&[b"- ", &doc.l(r).title[..]].concat()));
        out.push(b'\n');
    }
    out
}

/// One TF-IDF block: a `- ` bullet or `#` heading with its continuation lines.
struct Block {
    line: usize,
    tf: HashMap<String, f64>,
    words: Vec<String>,
}

/// Each `<!--.*-->` span (greedy) dropped: a sig regex is not the lesson text.
fn drop_comments(s: &[u8]) -> Vec<u8> {
    let Some(i) = find(s, b"<!--") else {
        return s.to_vec();
    };
    match s
        .windows(3)
        .rposition(|w| w == b"-->")
        .filter(|&e| e >= i + 4)
    {
        Some(e) => [&s[..i], &s[e + 3..]].concat(),
        None => s.to_vec(),
    }
}

/// The memory file's body: its front matter skipped, an unterminated one read as body.
fn memory_text(src: &[u8]) -> Vec<u8> {
    let (mut whole, mut body) = (Vec::new(), Vec::new());
    let mut fm = 0;
    for (i, l) in lines(src).iter().enumerate() {
        whole.push(b' ');
        whole.extend_from_slice(l);
        if i == 0 && l == b"---" {
            fm = 1;
            continue;
        }
        if fm == 1 {
            if l == b"---" {
                fm = 2;
            }
            continue;
        }
        body.push(b' ');
        body.extend_from_slice(l);
    }
    if fm == 1 {
        whole
    } else {
        body
    }
}

/// The file's blocks (each bullet or heading to the next), their words counted, and each word's
/// document frequency.
fn blocks(doc: &Doc) -> (Vec<Block>, HashMap<String, f64>) {
    let mut texts: Vec<(usize, Vec<u8>)> = Vec::new();
    for (i, l) in doc.raw.iter().enumerate() {
        let h = l.iter().take_while(|&&b| b == b'#').count();
        if l.starts_with(b"- ") || (h > 0 && l.get(h) == Some(&b' ')) {
            texts.push((i + 1, Vec::new()));
        }
        if let Some((_, t)) = texts.last_mut() {
            t.push(b' ');
            t.extend(drop_comments(l));
        }
    }
    let mut df: HashMap<String, f64> = HashMap::new();
    let mut out = Vec::new();
    for (line, t) in texts {
        let mut b = Block {
            line,
            tf: HashMap::new(),
            words: Vec::new(),
        };
        for w in toks(&t) {
            let c = b.tf.entry(w.clone()).or_insert(0.0);
            if *c == 0.0 {
                b.words.push(w.clone());
                *df.entry(w).or_insert(0.0) += 1.0;
            }
            *c += 1.0;
        }
        out.push(b);
    }
    (out, df)
}

/// The memory's tf-idf vector and its squared norm; a word no block has gets the highest idf.
fn memory_vec(memory: &[u8], idf: &HashMap<&str, f64>, nb: f64) -> (Vec<(String, f64)>, f64) {
    let mut mw: Vec<(String, f64)> = Vec::new();
    for w in toks(&memory_text(memory)) {
        match mw.iter_mut().find(|(k, _)| *k == w) {
            Some((_, c)) => *c += 1.0,
            None => mw.push((w, 1.0)),
        }
    }
    let mut mn = 0.0;
    for (w, c) in &mut mw {
        *c *= idf.get(w.as_str()).copied().unwrap_or((nb + 1.0).ln());
        mn += *c * *c;
    }
    (mw, mn)
}

/// "<cosine> <line> <first line>" of the block of `doc` the memory file restates most, "0.00 0 "
/// when none shares a word. Blocks are finer than lessons, so a long section does not dilute the
/// score of one bullet (MEMORY_DUP_MIN in agentctl-dream was set on them).
pub(crate) fn dup(memory: &[u8], doc: &Doc) -> Vec<u8> {
    let (blocks, df) = blocks(doc);
    let nb = blocks.len() as f64;
    let idf: HashMap<&str, f64> = df
        .iter()
        .map(|(w, d)| (w.as_str(), ((nb + 1.0) / (d + 1.0)).ln()))
        .collect();
    let norm = |b: &Block| {
        b.words
            .iter()
            .map(|w| (b.tf[w] * idf[w.as_str()]).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let (mw, mn) = memory_vec(memory, &idf, nb);
    let mw: HashMap<&str, f64> = mw.iter().map(|(w, c)| (w.as_str(), *c)).collect();
    let (mut best, mut bb) = (0.0, None);
    if mn > 0.0 {
        for b in &blocks {
            let dot: f64 = b
                .words
                .iter()
                .filter_map(|w| mw.get(w.as_str()).map(|m| b.tf[w] * idf[w.as_str()] * m))
                .sum();
            let bn = norm(b);
            if bn > 0.0 {
                let c = dot / (bn * mn.sqrt());
                if c > best {
                    (best, bb) = (c, Some(b.line));
                }
            }
        }
    }
    let mut out = format!("{best:.2} {} ", bb.unwrap_or(0)).into_bytes();
    if let Some(l) = bb {
        let raw = &doc.raw[l - 1];
        out.extend_from_slice(&raw[..raw.len().min(SHOWN)]);
    }
    out.push(b'\n');
    out
}
