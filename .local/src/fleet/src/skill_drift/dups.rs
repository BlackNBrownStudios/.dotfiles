//! `--dups`: lines one instruction home restates from another, by 4-word shingles, each pair with
//! the home that should keep it (instruction-homes.json ranks them).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::drive::dup_twin;
use super::{out, readlink_e, readlink_m, Ctx};
use crate::json::Value;

// Provisional, confidence low: revisit after two weeks of nightly counts (plan arch-instructions-one-home).
const MIN_CHARS: usize = 90; // mechanism: the scorer's shape, ported unchanged from the Python
const MIN_TOKENS: usize = 5; // mechanism: the scorer's shape, ported unchanged from the Python
const N: usize = 4; // mechanism: the n of the word n-grams
const THRESHOLD: f64 = 0.3; // mechanism: the scorer's shape, ported unchanged from the Python

/// The homes file: (kind, rank, globs) in its order.
type Kinds = Vec<(String, i64, Vec<String>)>;

fn load_kinds(path: &str) -> Result<Kinds, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let v = crate::json::parse(&text).ok_or("not JSON")?;
    let kinds = v.get("kinds").ok_or("KeyError: 'kinds'")?;
    let Value::Arr(ks) = kinds else {
        return Err("kinds is not a list".into());
    };
    let mut out = Vec::new();
    for k in ks {
        let kind = k.get("kind").ok_or("KeyError: 'kind'")?.text();
        let rank = match k.get("rank").ok_or("KeyError: 'rank'")? {
            Value::Str(s) => s.trim().parse::<i64>().map_err(|e| e.to_string())?,
            r => r.as_f64().ok_or("rank is not a number")?.trunc() as i64,
        };
        let Some(Value::Arr(gs)) = k.get("globs") else {
            return Err("globs is not a list".into());
        };
        let globs = gs.iter().map(Value::text).collect();
        out.push((kind, rank, globs));
    }
    if out.is_empty() || !out.iter().any(|k| k.0 == "global") {
        return Err("AssertionError()".into());
    }
    Ok(out)
}

/// `(?:- )?(?:match|unless|where):(?:\s|$)` matched at the start: where the value begins.
fn pattern_key(text: &str) -> Option<usize> {
    let rest = text.strip_prefix("- ").unwrap_or(text);
    let at = text.len() - rest.len();
    for k in ["match:", "unless:", "where:"] {
        if let Some(r) = rest.strip_prefix(k) {
            let end = at + k.len();
            return match r.chars().next() {
                None => Some(end),
                Some(c) if c.is_whitespace() => Some(end + c.len_utf8()),
                _ => None,
            };
        }
    }
    None
}

/// The lowered text cut to its `[a-z0-9]` runs.
fn tokens(text: &str) -> Vec<String> {
    let low = text.to_lowercase();
    low.split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

/// A string as Python's `json.dumps` writes it (ensure_ascii).
fn py_quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            '\u{8}' => o.push_str("\\b"),
            '\u{c}' => o.push_str("\\f"),
            ' '..='~' => o.push(c),
            _ => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    o.push_str(&format!("\\u{:04x}", u));
                }
            }
        }
    }
    o.push('"');
    o
}

/// A float as Python's repr writes it: the shortest form that reads back, `.0` on a whole one.
fn py_float(x: f64) -> String {
    let s = format!("{x}");
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("NaN") {
        s
    } else {
        format!("{s}.0")
    }
}

/// `round(x, 2)`: the exact value rounded to two places.
fn round2(x: f64) -> f64 {
    format!("{x:.2}").parse().unwrap_or(x)
}

struct Line {
    path: usize,
    lineno: usize,
    text: String,
    grams: Vec<u32>,
}

struct Side {
    home: String,
    rank: i64,
    file: String,
    line: usize,
    text: String,
}

impl Side {
    fn json(&self) -> String {
        format!(
            "{{\"home\": {}, \"rank\": {}, \"file\": {}, \"line\": {}, \"text\": {}}}",
            py_quote(&self.home),
            self.rank,
            py_quote(&self.file),
            self.line,
            py_quote(&self.text)
        )
    }
}

struct Item {
    score: f64,
    a: Side,
    b: Side,
    winner: String,
}

struct Dups<'a> {
    home: &'a str,
    global: &'a str,
    kinds: Kinds,
}

impl Dups<'_> {
    /// (home, rank): the global file is CLAUDE_MD; any other path takes the first kind whose glob
    /// matches.
    fn home_of(&self, path: &str) -> (String, i64) {
        if path == self.global {
            let r = self
                .kinds
                .iter()
                .find(|k| k.0 == "global")
                .map_or(0, |k| k.1);
            return ("global".into(), r);
        }
        for (kind, rank, globs) in &self.kinds {
            if globs.iter().any(|g| crate::ere::glob(g, path)) {
                return (kind.clone(), *rank);
            }
        }
        ("other".into(), 0)
    }

    fn tilde(&self, path: &str) -> String {
        match path.strip_prefix(&format!("{}/", self.home)) {
            Some(r) => format!("~/{r}"),
            None => path.to_string(),
        }
    }
}

/// The lines of one file worth comparing: long enough, outside AUTO blocks, and not the regex of
/// a replaces: row (two rows guarding one command share syntax, not an instruction).
fn file_lines(raw: &str) -> Vec<(usize, String)> {
    let mut raw: Vec<&str> = raw.split('\n').collect();
    if let Some(first) = raw.first_mut() {
        *first = first.trim_start_matches('\u{feff}');
    }
    let mut front =
        !raw.is_empty() && raw[0].trim() == "---" && raw[1..].iter().any(|t| t.trim() == "---");
    let mut block: Option<usize> = None;
    let mut skip = false;
    let mut out = Vec::new();
    for (i, line) in raw.iter().enumerate() {
        let i = i + 1;
        let indent = line.chars().count() - line.trim_start().chars().count();
        let text = line.trim();
        if front && i > 1 && text == "---" {
            front = false;
            continue;
        }
        if let Some(b) = block {
            if text.is_empty() || indent > b {
                continue;
            }
        }
        block = None;
        if front {
            if let Some(end) = pattern_key(text) {
                let value = text[end..].trim();
                if value.is_empty() || value.starts_with('|') || value.starts_with('>') {
                    block = Some(indent + if text.starts_with("- ") { 2 } else { 0 });
                }
                continue;
            }
        }
        if text.starts_with("<!-- AUTO:START") {
            skip = true;
            continue;
        }
        if text.starts_with("<!-- AUTO:END") {
            skip = false;
            continue;
        }
        if skip || text.chars().count() < MIN_CHARS {
            continue;
        }
        out.push((i, text.to_string()));
    }
    out
}

impl Ctx {
    pub(super) fn dups(&mut self) -> i32 {
        let mut corpus = self.dup_corpus();
        if corpus.is_empty() {
            eprintln!("skill-drift --dups: no docs found - refusing to report success");
            return 2;
        }
        let mut global = readlink_e(&self.claude_md).unwrap_or_default();
        // Each --file on a worktree copy, of a repo whose main checkout holds corpus files, is read
        // in place of its main-checkout twin (as the global file too when that is the twin), or
        // beside them when it is new. Any other path outside the corpus is not read, so it has no
        // pairs. Every --file is swapped, so two copies one branch adds pair with each other.
        let mut only: HashSet<String> = HashSet::new();
        for f in self.dups_files.clone() {
            let f = readlink_m(&f);
            only.insert(f.clone());
            if !Path::new(&f).is_file() || corpus.contains(&f) {
                continue;
            }
            let (main, twin) = dup_twin(&f).unwrap_or_default();
            if !twin.is_empty() && Path::new(&twin).exists() && !corpus.contains(&twin) {
                continue;
            }
            let pre = format!("{main}/");
            if !main.is_empty() && corpus.iter().any(|c| c.starts_with(&pre)) {
                corpus.retain(|c| *c != twin);
                if twin == global {
                    global = f.clone();
                }
                corpus.push(f);
            }
        }
        let homes = format!("{}/instruction-homes.json", self.agentctl);
        if std::fs::File::open(&homes).is_err() {
            eprintln!("skill-drift --dups: no {homes} - no rank to pick a winner by");
            return 2;
        }
        let kinds = match load_kinds(&homes) {
            Ok(k) => k,
            Err(e) => {
                eprintln!("skill-drift --dups: {homes} is not a homes file (kinds with kind, rank, globs; one named global): {e}");
                return 2;
            }
        };
        let d = Dups {
            home: &self.home,
            global: &global,
            kinds,
        };
        self.dups_run(&d, &corpus, &only)
    }

    fn dups_run(&self, d: &Dups, corpus: &[String], only: &HashSet<String>) -> i32 {
        let (paths, lines, ngrams) = read_corpus(corpus);
        let nread = paths.len();
        if nread == 0 {
            eprintln!("skill-drift --dups: no readable docs - refusing to report success");
            return 2;
        }
        let homes: Vec<(String, i64)> = paths.iter().map(|p| d.home_of(p)).collect();
        let pairs = score_pairs(&lines, &homes, ngrams);
        let side = |n: usize| {
            let l = &lines[n];
            let (home, rank) = homes[l.path].clone();
            Side {
                home,
                rank,
                file: d.tilde(&paths[l.path]),
                line: l.lineno,
                text: l.text.chars().take(160).collect(),
            }
        };
        let mut items: Vec<Item> = pairs
            .iter()
            .map(|&(score, a, b)| item(score, side(a), side(b)))
            .collect();
        if !only.is_empty() {
            let real = |s: &Side| readlink_m(&s.file.replacen('~', d.home, 1));
            items.retain(|i| only.contains(&real(&i.a)) || only.contains(&real(&i.b)));
        }
        let involved = items
            .iter()
            .flat_map(|i| [(i.a.file.as_str(), i.a.line), (i.b.file.as_str(), i.b.line)])
            .collect::<HashSet<(&str, usize)>>()
            .len();
        let by_home = by_home(&items);
        if self.json {
            print_json(&items, &by_home, nread, involved);
        } else {
            print_text(&items, &by_home, nread, involved);
            if self.dups_check && !items.is_empty() {
                out("skill-drift --dups --check: remove each restated line, keep the winning copy");
            }
        }
        i32::from(!items.is_empty() && (self.dups_check || !only.is_empty()))
    }
}

/// The readable corpus files, their comparable lines with interned n-grams, and the gram count.
fn read_corpus(corpus: &[String]) -> (Vec<String>, Vec<Line>, usize) {
    let mut paths: Vec<String> = Vec::new();
    let mut lines: Vec<Line> = Vec::new();
    let mut gram_id: HashMap<String, u32> = HashMap::new();
    for path in corpus.iter().filter(|p| !p.is_empty()) {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let pi = paths.len();
        paths.push(path.clone());
        for (lineno, text) in file_lines(&String::from_utf8_lossy(&bytes)) {
            let tok = tokens(&text);
            if tok.len() < MIN_TOKENS {
                continue;
            }
            let mut grams: Vec<u32> = (0..=tok.len() - N)
                .map(|k| {
                    let next = gram_id.len() as u32;
                    *gram_id.entry(tok[k..k + N].join(" ")).or_insert(next)
                })
                .collect();
            grams.sort_unstable();
            grams.dedup();
            lines.push(Line {
                path: pi,
                lineno,
                text,
                grams,
            });
        }
    }
    let n = gram_id.len();
    (paths, lines, n)
}

/// (score, a, b) for each pair of lines in two files whose gram Jaccard reaches THRESHOLD, best
/// first, through an inverted index so only lines sharing a gram are scored.
fn score_pairs(lines: &[Line], homes: &[(String, i64)], ngrams: usize) -> Vec<(f64, usize, usize)> {
    let mut index: Vec<Vec<usize>> = vec![Vec::new(); ngrams];
    for (n, l) in lines.iter().enumerate() {
        for &g in &l.grams {
            index[g as usize].push(n);
        }
    }
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    let mut shared = vec![0usize; lines.len()];
    let mut touched: Vec<usize> = Vec::new();
    for (a, la) in lines.iter().enumerate() {
        for &g in &la.grams {
            for &b in &index[g as usize] {
                if b > a && lines[b].path != la.path {
                    if shared[b] == 0 {
                        touched.push(b);
                    }
                    shared[b] += 1;
                }
            }
        }
        for &b in &touched {
            let c = shared[b];
            shared[b] = 0;
            let score = c as f64 / (la.grams.len() + lines[b].grams.len() - c) as f64;
            // Every anchor is one generated template, so two anchors always share its lines.
            let both_anchor = homes[la.path].0 == "anchor" && homes[lines[b].path].0 == "anchor";
            if score >= THRESHOLD && !both_anchor {
                pairs.push((score, a, b));
            }
        }
        touched.clear();
    }
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    pairs
}

/// One pair, its winner the higher-ranked home ("pick" on a tie).
fn item(score: f64, a: Side, b: Side) -> Item {
    let winner = if a.rank == b.rank {
        "pick".to_string()
    } else if a.rank > b.rank {
        a.home.clone()
    } else {
        b.home.clone()
    };
    Item {
        score: round2(score),
        a,
        b,
        winner,
    }
}

/// Pairs per sorted home pair, as Counter.most_common: by count, ties in first-seen order.
fn by_home(items: &[Item]) -> Vec<(String, usize)> {
    let mut by_home: Vec<(String, usize)> = Vec::new();
    for i in items {
        let mut hs = [i.a.home.as_str(), i.b.home.as_str()];
        hs.sort_unstable();
        let k = hs.join("/");
        match by_home.iter_mut().find(|e| e.0 == k) {
            Some(e) => e.1 += 1,
            None => by_home.push((k, 1)),
        }
    }
    by_home.sort_by(|x, y| y.1.cmp(&x.1));
    by_home
}

/// The report as the Python's json.dumps wrote it.
fn print_json(items: &[Item], by_home: &[(String, usize)], nread: usize, involved: usize) {
    let bh: Vec<String> = by_home
        .iter()
        .map(|(k, v)| format!("{}: {v}", py_quote(k)))
        .collect();
    let it: Vec<String> = items
        .iter()
        .map(|i| {
            format!(
                "{{\"score\": {}, \"a\": {}, \"b\": {}, \"winner\": {}}}",
                py_float(i.score),
                i.a.json(),
                i.b.json(),
                py_quote(&i.winner)
            )
        })
        .collect();
    out(&format!(
        "{{\"files\": {nread}, \"pairs\": {}, \"lines\": {involved}, \"threshold\": {}, \"by_home\": {{{}}}, \"items\": [{}]}}",
        items.len(),
        py_float(THRESHOLD),
        bh.join(", "),
        it.join(", ")
    ));
}

fn print_text(items: &[Item], by_home: &[(String, usize)], nread: usize, involved: usize) {
    for i in items {
        let (a, b) = (&i.a, &i.b);
        out(&format!(
            "  {:.2}  {} {}:{}  <->  {} {}:{}  winner: {}",
            i.score, a.home, a.file, a.line, b.home, b.file, b.line, i.winner
        ));
        out(&format!(
            "        {}",
            a.text.chars().take(100).collect::<String>()
        ));
        out(&format!(
            "        {}",
            b.text.chars().take(100).collect::<String>()
        ));
    }
    for (k, v) in by_home {
        out(&format!("  {v:3}  {k}"));
    }
    out(&format!(
        "skill-drift --dups: {} pair(s), {involved} line(s) across {nread} file(s)",
        items.len()
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_print_as_python_repr() {
        assert_eq!(py_float(round2(1.0)), "1.0");
        assert_eq!(py_float(round2(1.0 / 3.0)), "0.33");
        assert_eq!(py_float(THRESHOLD), "0.3");
        assert_eq!(py_float(round2(0.125)), "0.12");
    }

    #[test]
    fn strings_escape_as_ensure_ascii() {
        assert_eq!(py_quote("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
        assert_eq!(py_quote("caf\u{e9}"), "\"caf\\u00e9\"");
        assert_eq!(py_quote("\u{1f600}"), "\"\\ud83d\\ude00\"");
        assert_eq!(py_quote("\u{7f}"), "\"\\u007f\"");
    }

    #[test]
    fn pattern_keys_and_their_block_scalars_are_skipped() {
        assert_eq!(pattern_key("- match: x"), Some(9));
        assert_eq!(pattern_key("where:"), Some(6));
        assert_eq!(pattern_key("matcher: x"), None);
        let long = "y".repeat(100);
        let doc =
            format!("---\nreplaces:\n  - match: |\n      {long}\n    why: {long}\n---\n{long}\n");
        let kept: Vec<usize> = file_lines(&doc).into_iter().map(|l| l.0).collect();
        assert_eq!(kept, vec![5, 7]);
    }

    #[test]
    fn tokens_keep_ascii_alnum_runs() {
        assert_eq!(
            tokens("Run `fleet-bench kpi` NOW!"),
            vec!["run", "fleet", "bench", "kpi", "now"]
        );
    }
}
