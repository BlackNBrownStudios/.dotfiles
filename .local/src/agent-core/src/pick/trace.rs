//! The function trace's sums (tests/pick-trace.sh `_test_pick_trace_sums`): each function of the
//! scope's files and each top-level statement summed, so a map taken at one commit can tell which
//! of them a later change touched. [`sums`] returns the texts summed, which `_test_pick_trace_read`
//! reads back by id, and the sum lines.
//!
//! A statement is a line less its comment, with the lines that go on it (after one ending in `\`,
//! `|`, `&&` or `||`, or inside a quote, heredoc or `$( )` it opened), led by the first lines of the
//! blocks around it (each opener less indented above it, and one at its indent [`keep`] says the
//! line stays in), so a changed `if` or `case` line changes the sum of each statement inside it. A
//! sum ends in `!` when its own lines name exit, return, exec, break, continue or set, or a function
//! of the scope that can stop the script ([`stops`]), which change whether what follows runs. Why:
//! plan ci-queue-run-pick P7; a guard such as `|| die` names no stop word.

use super::span::{skip_blank, Line, Spans};
use super::{blank, records};
use std::collections::{HashMap, HashSet};

/// The words a stop test reads: the runs of `[A-Za-z0-9_-]`.
fn words(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    s.split(|c| !(c.is_ascii_alphanumeric() || *c == b'_' || *c == b'-'))
        .filter(|w| !w.is_empty())
}

/// `^[[:space:]]*<kw>([^A-Za-z0-9_]|$)`.
fn starts_kw(s: &[u8], kw: &[u8]) -> bool {
    let i = skip_blank(s, 0);
    s[i..].starts_with(kw)
        && s.get(i + kw.len())
            .is_none_or(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))
}

/// `^[[:space:]]*case[[:space:]].*[[:space:]]in([[:space:]]*(#.*)?)?$`: a `case` opener.
fn case_in(o: &[u8]) -> bool {
    let i = skip_blank(o, 0);
    if !o[i..].starts_with(b"case") || !o.get(i + 4).is_some_and(|c| blank(*c)) {
        return false;
    }
    (i + 6..o.len()).any(|p| {
        blank(o[p - 1]) && o[p..].starts_with(b"in") && {
            let t = &o[p + 2..];
            let j = skip_blank(t, 0);
            j == t.len() || t[j] == b'#'
        }
    })
}

/// Whether line `s`, at the indent of the open block line `o`, stays in that block: a `then`, `do`,
/// `else` or `elif`, or any line but `esac` under a `case`.
fn keep(o: &[u8], s: &[u8]) -> bool {
    [&b"then"[..], b"do", b"else", b"elif"]
        .iter()
        .any(|k| starts_kw(s, k))
        || case_in(o) && !starts_kw(s, b"esac")
}

/// Whether a statement goes on to the next line: it ends in `\`, `|` or `&&`.
fn continues(s: &[u8]) -> bool {
    let k = s.len() - s.iter().rev().take_while(|c| blank(**c)).count();
    let s = &s[..k];
    matches!(s.last(), Some(b'\\' | b'|')) || s.ends_with(b"&&")
}

/// The names that stop the script: exit, exec and each function whose body names one, to any depth.
fn stops(sp: &Spans, lines: &[Vec<&[u8]>]) -> HashSet<Vec<u8>> {
    let mut stopn: HashSet<Vec<u8>> = [b"exit".to_vec(), b"exec".to_vec()].into();
    let mut stopid = HashSet::new();
    loop {
        let mut more = false;
        for (f, ls) in lines.iter().enumerate() {
            if sp.files[f].bad {
                continue;
            }
            for (i, s) in ls.iter().enumerate() {
                let ln = sp.line(f, i as i64 + 1);
                if ln.sid == 0 || stopid.contains(&ln.sid) {
                    continue;
                }
                let s = if ln.cc > 0 { &s[..ln.cc - 1] } else { s };
                if words(s).any(|w| stopn.contains(w)) {
                    stopid.insert(ln.sid);
                    more = true;
                    stopn.extend(sp.names(ln.sid).iter().map(|n| n.as_bytes().to_vec()));
                }
            }
        }
        if !more {
            return stopn;
        }
    }
}

/// The texts summed, by id, in the order first written.
#[derive(Default)]
struct Texts {
    order: Vec<String>,
    text: HashMap<String, Vec<u8>>,
}

impl Texts {
    fn put(&mut self, id: &str, s: &[u8]) {
        let t = self.text.entry(id.to_string()).or_insert_with(|| {
            self.order.push(id.to_string());
            vec![]
        });
        t.extend_from_slice(s);
        t.push(b'\n');
    }
}

/// One index line: a file [`Spans`] cannot read, or an id with its file, function and stop mark.
enum Entry {
    Bad(String),
    Id {
        id: String,
        file: String,
        func: String,
        stop: bool,
    },
}

const STOP_WORDS: [&[u8]; 6] = [b"exit", b"return", b"exec", b"break", b"continue", b"set"];

/// The statement id `t<f>.<u>` of file `f` (0-based), `t<f>.` before its first statement.
fn tname(f: usize, u: usize) -> String {
    if u == 0 {
        format!("t{}.", f + 1)
    } else {
        format!("t{}.{u}", f + 1)
    }
}

/// A top-level line cut at its comment column, trailing blanks dropped; a function's line whole.
fn top_text<'a>(raw: &'a [u8], ln: &Line) -> &'a [u8] {
    if ln.sid != 0 || ln.cc == 0 {
        return raw;
    }
    let s = &raw[..ln.cc - 1];
    &s[..s.len() - s.iter().rev().take_while(|c| blank(**c)).count()]
}

/// File `f`'s lines into `texts`: a function's to its id, each top-level statement's to its own,
/// with one index entry a statement.
fn top(
    f: usize,
    name: &str,
    sp: &Spans,
    ls: &[&[u8]],
    stopn: &HashSet<Vec<u8>>,
    texts: &mut Texts,
    index: &mut Vec<Entry>,
) {
    let mut blocks: Vec<(usize, Vec<u8>)> = vec![];
    let (mut u, mut cont) = (0usize, false);
    let mut stop = HashSet::new();
    for (i, raw) in ls.iter().enumerate() {
        let ln = sp.line(f, i as i64 + 1);
        let s = top_text(raw, &ln);
        let out = if ln.sid != 0 {
            cont = false;
            ln.sid.to_string()
        } else if ln.ql {
            tname(f, u)
        } else if matches!(s.iter().find(|c| !blank(**c)), None | Some(b'#')) {
            continue;
        } else if cont {
            tname(f, u)
        } else {
            let ind = skip_blank(s, 0);
            while blocks
                .last()
                .is_some_and(|(bi, bt)| *bi > ind || *bi == ind && !keep(bt, s))
            {
                blocks.pop();
            }
            u += 1;
            let out = tname(f, u);
            for (_, bt) in &blocks {
                texts.put(&out, bt);
            }
            blocks.push((ind, s.to_vec()));
            out
        };
        texts.put(&out, s);
        if ln.sid != 0 {
            continue;
        }
        cont = !ln.h && continues(s);
        if words(s).any(|w| STOP_WORDS.contains(&w) || stopn.contains(w)) {
            stop.insert(u);
        }
    }
    for j in 1..=u {
        index.push(Entry::Id {
            id: tname(f, j),
            file: name.to_string(),
            func: "(top)".into(),
            stop: stop.contains(&j),
        });
    }
}

/// The index lines: each bad file as `-\tfile`, then one line per
/// (file, func) in first-seen order, its sums and ids comma-joined.
fn join(index: Vec<Entry>, texts: &Texts, hash: impl Fn(&[u8]) -> String) -> Vec<u8> {
    let mut out = vec![];
    let mut order: Vec<(String, String)> = vec![];
    let mut joined: HashMap<(String, String), (String, String)> = HashMap::new();
    let mut sum: HashMap<String, String> = HashMap::new();
    for e in index {
        match e {
            Entry::Bad(file) => out.extend_from_slice(format!("-\t{file}\n").as_bytes()),
            Entry::Id {
                id,
                file,
                func,
                stop,
            } => {
                let h = sum
                    .entry(id.clone())
                    .or_insert_with(|| texts.text.get(&id).map(|t| hash(t)).unwrap_or_default());
                let sm = format!("{h}{}", if stop { "!" } else { "" });
                let k = (file, func);
                match joined.get_mut(&k) {
                    Some((s, i)) => {
                        s.push(',');
                        s.push_str(&sm);
                        i.push(',');
                        i.push_str(&id);
                    }
                    None => {
                        order.push(k.clone());
                        joined.insert(k, (sm, id));
                    }
                }
            }
        }
    }
    for k in order {
        let (s, i) = &joined[&k];
        out.extend_from_slice(format!("{}\t{}\t{s}\t{i}\n", k.0, k.1).as_bytes());
    }
    out
}

/// The sums of `files` (path, text at HEAD): `<file>\t<function>\t<sums>\t<ids>` for each function,
/// and `<file>\t(top)\t<sums>\t<ids>` for each file's top-level code, one sum a statement, a stop
/// statement's ending in `!`; a name defined twice in a file has one sum and id each, comma-joined,
/// in file order. A file [`Spans`] cannot read is the line `-\t<file>`, and those lines come first,
/// even when no file reads (the awk this replaced printed nothing then, which read as no change).
/// Returns the texts summed by id, then the lines; `hash` sums one text.
pub fn sums(
    files: &[(String, Vec<u8>)],
    hash: impl Fn(&[u8]) -> String,
) -> (Vec<(String, Vec<u8>)>, Vec<u8>) {
    let mut sp = Spans::default();
    let lines: Vec<Vec<&[u8]>> = files.iter().map(|(_, t)| records(t)).collect();
    for ls in &lines {
        let f = sp.add_file();
        for l in ls {
            sp.span(f, l);
        }
    }
    sp.finish();
    let stopn = stops(&sp, &lines);
    let mut texts = Texts::default();
    let mut index = vec![];
    for (f, (name, _)) in files.iter().enumerate() {
        if sp.files[f].bad {
            index.push(Entry::Bad(name.clone()));
        } else {
            top(f, name, &sp, &lines[f], &stopn, &mut texts, &mut index);
        }
    }
    for id in 1..=sp.fname.len() {
        let f = sp.ffile[id - 1];
        if !sp.files[f].bad {
            for func in sp.names(id) {
                index.push(Entry::Id {
                    id: id.to_string(),
                    file: files[f].0.clone(),
                    func: func.clone(),
                    stop: false,
                });
            }
        }
    }
    let out = join(index, &texts, hash);
    let texts = texts.order.into_iter().map(|id| {
        let t = texts.text.remove(&id).unwrap_or_default();
        (id, t)
    });
    (texts.collect(), out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in sum that shows the text it summed.
    fn show(t: &[u8]) -> String {
        String::from_utf8_lossy(t).replace('\n', "|")
    }

    fn run(files: &[(&str, &str)]) -> (HashMap<String, String>, String) {
        let files: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(n, t)| (n.to_string(), t.as_bytes().to_vec()))
            .collect();
        let (texts, out) = sums(&files, show);
        let texts = texts
            .into_iter()
            .map(|(k, v)| (k, String::from_utf8(v).unwrap()))
            .collect();
        (texts, String::from_utf8(out).unwrap())
    }

    #[test]
    fn functions_and_statements_get_one_sum_each() {
        let (texts, out) = run(&[("a.sh", "x=1 # set x\nf() {\n  echo a\n}\nf\n")]);
        assert_eq!(texts["1"], "f() {\n  echo a\n}\n");
        assert_eq!(texts["t1.1"], "x=1\n");
        assert_eq!(texts["t1.2"], "f\n");
        assert_eq!(
            out,
            "a.sh\t(top)\tx=1|,f|\tt1.1,t1.2\na.sh\tf\tf() {|  echo a|}|\t1\n"
        );
    }

    #[test]
    fn a_comment_inside_a_continued_statement_is_skipped_and_keeps_it_open() {
        let (texts, out) = run(&[("a.sh", "foo |\n  # why\n  bar\nbaz\n")]);
        assert_eq!(texts["t1.1"], "foo |\n  bar\n");
        assert_eq!(texts["t1.2"], "baz\n");
        assert!(!texts.contains_key("t1.3"));
        assert_eq!(out, "a.sh\t(top)\tfoo ||  bar|,baz|\tt1.1,t1.2\n");
    }

    #[test]
    fn a_block_opener_leads_each_statement_inside_it() {
        let (texts, _) = run(&[(
            "a.sh",
            "if true; then\n  a\nelse\n  b\nfi\ncase $x in\n  y) c ;;\nesac\n",
        )]);
        assert_eq!(texts["t1.2"], "if true; then\n  a\n");
        assert_eq!(texts["t1.3"], "if true; then\nelse\n");
        assert_eq!(texts["t1.4"], "if true; then\nelse\n  b\n");
        assert_eq!(texts["t1.7"], "case $x in\n  y) c ;;\n");
        assert_eq!(texts["t1.8"], "esac\n");
    }

    #[test]
    fn a_stop_word_or_a_function_that_stops_marks_the_statement() {
        let (_, out) = run(&[(
            "a.sh",
            "die() {\n  exit 1\n}\nok || die\nrun \\\n  more\nset -e\n",
        )]);
        assert!(
            out.starts_with("a.sh\t(top)\tok || die|!,run \\|  more|,set -e|!\t"),
            "{out}"
        );
    }

    #[test]
    fn an_unreadable_file_is_a_dash_line_first_even_alone() {
        let (_, out) = run(&[("a.sh", "f() {\n"), ("b.sh", "g() { :; }\n")]);
        assert_eq!(out, "-\ta.sh\nb.sh\tg\tg() { :; }|\t2\n");
        let (_, out) = run(&[("a.sh", "f() {\n")]);
        assert_eq!(out, "-\ta.sh\n");
    }

    #[test]
    fn case_in_needs_a_blank_on_each_side() {
        assert!(case_in(b"case $x in"));
        assert!(case_in(b"  case \"$1\" in # why"));
        assert!(!case_in(b"case in"));
        assert!(!case_in(b"case $x inx"));
    }
}
