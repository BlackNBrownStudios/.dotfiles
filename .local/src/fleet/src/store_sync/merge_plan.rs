//! store-sync's `plan` and `board` merge drivers (`merge-plan`, `merge-board`): a clean text merge stands, and each
//! conflicted hunk of `git merge-file --diff3 --marker-size=40` settles on its own ([`settle_hunks`]).
//!
//! `plan` (`plans/**/*.md`, ar-7188): two hosts ticked one phase with their own proof, or appended Results, in one
//! sync window, and the text merge stopped the store three times on 2026-11-30; a plain union keeps both ticked copies.
//! In a hunk a base phase line (`- [ ]`, `- [-]`, `- [x]`) pairs with each side's copy of the same phase: the same
//! leading `P<n>` token, else one text after the box starting with the other's at a word boundary. A pair prints
//! once at the furthest tick ([x] > [-] > [ ]), with the text of the side that changed it from the base, so a
//! rewording survives the other side's tick. When both changed the text, the furthest tick's line wins, then the
//! longer, then the greater, so either host's merge reads the same. A row mark, `<!-- row:<id> -->` (agent-queue add
//! --plan writes it), is no part of a line's text: a mark one line of each side holds pairs those lines first
//! (unless a side moved it to another phase's line), and the pair prints with the mark a side changed. Other lines
//! merge as merge-lesson's do: a line the other side removed goes, one it added follows this side's (a blank line
//! before a paragraph or heading), one both added prints once. An unclosed hunk is an error; a CRLF file's CRs stay.
//!
//! `board` (a project's sheet, its version sheets and `outbox.md`, ar-6829), three steps:
//!  1. An id both sides took for a different row (the base lacks it) is a collision: this side's row takes the next
//!     id past every id of its code in the project at HEAD and the remote tips, and every mention of the old id on a
//!     line this side added follows it. Version sheets skip it: their rows came from a sheet, so one id is one row.
//!  2. The text merge, hunks settled with no phase pairing, and a row's indented lines go with a row line a side
//!     removed, so an outbox line one host consumed stays gone and an archived row leaves no note behind (ar-8531).
//!  3. An id that then stands twice keeps the copy that differs from the base's; of two, the one whose box moved, and
//!     of two moves the close (ar-6521), else the first. Its note follows it when the kept copy has none.
//!
//! The old id is logged, and once the merge is committed follow_merges points its queue item at the new id (ar-6517).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::Ctx;

/// The answer for `merge-plan B O T P` and `merge-board B O T P`: 0 with the merge in O, 1 a conflict.
pub fn run(ctx: &Ctx, verb: &str, args: &[&str]) -> Option<i32> {
    if verb != "merge-plan" && verb != "merge-board" {
        return None;
    }
    let [b, o, t, p] = args else {
        eprintln!("store-sync: {verb} needs <base> <ours> <theirs> <path>");
        return Some(2);
    };
    let (b, o, t) = (Path::new(b), Path::new(o), Path::new(t));
    let out = if verb == "merge-plan" {
        settle_merge(b, o, t, false)
    } else {
        merge_board(ctx, b, o, t, p)
    };
    Some(match out {
        Some(m) if std::fs::write(o, &m).is_ok() => 0,
        _ => 1,
    })
}

/// The text merge; each conflicted hunk settles by [`settle_hunks`]. None for an error (a binary side, exit 128 and
/// up) or a hunk that does not close.
fn settle_merge(base: &Path, ours: &Path, theirs: &Path, board: bool) -> Option<Vec<u8>> {
    let (rc, out) = super::merge_file_rc(&[], base, ours, theirs)?;
    if rc == 0 {
        return Some(out);
    }
    if rc >= 128 {
        return None;
    }
    let (rc, d3) = super::merge_file_rc(&["--diff3", "--marker-size=40"], base, ours, theirs)?;
    if rc >= 128 {
        return None;
    }
    settle_hunks(&String::from_utf8_lossy(&d3), board).map(String::into_bytes)
}

/// A file's lines as awk reads them: split on newlines, a last one without included.
fn lines(s: &str) -> Vec<&str> {
    let mut v: Vec<&str> = s.split('\n').collect();
    if v.last() == Some(&"") {
        v.pop();
    }
    v
}

/// awk's `[:space:]`.
fn sp(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

fn live(l: &str) -> bool {
    l.chars().any(|c| !sp(c))
}

fn len(s: &str) -> usize {
    s.chars().count()
}

fn alnum(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
}

/// The checklist head `^[[:space:]]*[-*+] \[[ xX-]\]` and, with `trail`, the blanks after it: its byte length and box.
fn head_at(l: &str, trail: bool) -> Option<(usize, char)> {
    let s = l.trim_start_matches(sp);
    let at = l.len() - s.len();
    let b = s.as_bytes();
    if b.len() < 5
        || !b"-*+".contains(&b[0])
        || &b[1..3] != b" ["
        || !b" xX-".contains(&b[3])
        || b[4] != b']'
    {
        return None;
    }
    let mut end = at + 5;
    if trail {
        end = l.len() - l[end..].trim_start_matches(sp).len();
    }
    Some((end, b[3] as char))
}

fn boxc(l: &str) -> Option<char> {
    head_at(l, false).map(|h| h.1)
}

fn rank(l: &str) -> u8 {
    match boxc(l) {
        Some(' ') => 0,
        Some('-') => 1,
        _ => 2,
    }
}

fn head(l: &str) -> &str {
    head_at(l, true).map_or("", |(e, _)| &l[..e])
}

/// The id `[a-z][a-z0-9]*-[0-9]+` at the start of `s`: its byte length.
fn id_len(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    if !b.first()?.is_ascii_lowercase() {
        return None;
    }
    let mut i = 1 + b[1..]
        .iter()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .count();
    if b.get(i) != Some(&b'-') {
        return None;
    }
    i += 1;
    let d = b[i..].iter().take_while(|c| c.is_ascii_digit()).count();
    (d > 0).then_some(i + d)
}

/// Each match of `<!-- row:<id> -->` in `l`, left to right and not overlapping: (start, len).
fn marks_in(l: &str) -> Vec<(usize, usize)> {
    const PRE: &str = "<!-- row:";
    let (mut v, mut from) = (Vec::new(), 0);
    while let Some(i) = l[from..].find(PRE).map(|i| i + from) {
        let rest = &l[i + PRE.len()..];
        match id_len(rest).filter(|&n| rest[n..].starts_with(" -->")) {
            Some(n) => {
                let n = PRE.len() + n + 4;
                v.push((i, n));
                from = i + n;
            }
            None => from = i + 1,
        }
    }
    v
}

/// A line count by bare text, as [`Settle::count`] makes it.
type Counts = HashMap<String, i64>;

/// The count of `k` in `c`, 0 when it is absent.
fn cnt(c: &Counts, k: &str) -> i64 {
    c.get(k).copied().unwrap_or(0)
}

/// A pass over one diff3 output.
struct Settle {
    board: bool,
    out: String,
    prev: String,
    dead: bool,
}

impl Settle {
    /// A line's row mark, as row_mark reads it (plans.rs): the last outside a code span; none in board mode.
    fn mark(&self, l: &str) -> Option<(usize, usize)> {
        if self.board {
            return None;
        }
        marks_in(l).into_iter().rfind(|&(s, n)| {
            l[..s].matches('`').count().is_multiple_of(2) || !l[s + n..].contains('`')
        })
    }

    fn mark_s<'a>(&self, l: &'a str) -> &'a str {
        self.mark(l).map_or("", |(s, n)| &l[s..s + n])
    }

    fn bare(&self, l: &str) -> String {
        match self.mark(l) {
            None => l.to_string(),
            Some((s, n)) => format!("{}{}", l[..s].trim_end_matches(' '), &l[s + n..]),
        }
    }

    fn text(&self, l: &str) -> String {
        let b = self.bare(l);
        let s = head_at(&b, true).map_or(&b[..], |(e, _)| &b[e..]);
        s.strip_suffix('\r').unwrap_or(s).to_string()
    }

    /// The leading `P<n>` token of a line's text, when no letter or digit follows it.
    fn key(&self, l: &str) -> String {
        let t = self.text(l);
        let b = t.as_bytes();
        if b.first() != Some(&b'P') {
            return String::new();
        }
        let d = b[1..].iter().take_while(|c| c.is_ascii_digit()).count();
        if d == 0 {
            return String::new();
        }
        let mut n = 1 + d;
        if b.get(n).is_some_and(u8::is_ascii_alphabetic) {
            n += 1;
        }
        if alnum(&t[n..]) {
            return String::new();
        }
        t[..n].to_string()
    }

    fn same(&self, a: &str, b: &str) -> bool {
        let (ka, kb) = (self.key(a), self.key(b));
        if !ka.is_empty() || !kb.is_empty() {
            return ka == kb;
        }
        let (mut a, mut b) = (self.text(a), self.text(b));
        if len(&a) > len(&b) {
            std::mem::swap(&mut a, &mut b);
        }
        !a.is_empty() && b.starts_with(&a) && !alnum(&b[a.len()..])
    }

    fn put(&mut self, l: &str) {
        self.out.push_str(l);
        self.out.push('\n');
        self.prev = l.to_string();
    }

    /// In board mode, whether the line is an indented line of a row line this hunk removed.
    fn orphan(&mut self, l: &str, removed: bool) -> bool {
        if !self.board {
            return false;
        }
        if l.starts_with([' ', '\t']) && live(l) {
            return self.dead;
        }
        self.dead = live(l) && removed;
        false
    }

    /// The text a pair prints: the side that changed it from the base `c` at the furthest tick.
    fn wording(&self, a: &str, b: &str, c: &str) -> String {
        if rank(a) == rank(b) {
            if a == c || b == c {
                return if a == c { b } else { a }.to_string();
            }
            if len(a) != len(b) {
                return if len(a) > len(b) { a } else { b }.to_string();
            }
            return a.max(b).to_string();
        }
        let (w, l) = if rank(a) > rank(b) { (a, b) } else { (b, a) };
        let tc = self.text(c);
        if self.text(w) == tc && self.text(l) != tc {
            let cr = if l.ends_with('\r') { "\r" } else { "" };
            return format!("{}{}{cr}", head(w), self.text(l));
        }
        w.to_string()
    }

    /// The line a pair prints, with the mark that differs from the base's, else the one either has.
    fn better(&self, a: &str, b: &str, c: &str) -> String {
        let m = moved(self.mark_s(a), self.mark_s(b), self.mark_s(c));
        let l = self.wording(&self.bare(a), &self.bare(b), &self.bare(c));
        if m.is_empty() {
            return l;
        }
        let (a, b) = if b > a { (b, a) } else { (a, b) };
        for x in [a, b] {
            if self.bare(x) == l && self.mark_s(x) == m {
                return x.to_string();
            }
        }
        match l.strip_suffix('\r') {
            Some(s) => format!("{s} {m}\r"),
            None => format!("{l} {m}"),
        }
    }

    /// The one of the phase lines `at` of `a` that holds the mark of `l`; None for none or two.
    fn bymark(&self, l: &str, a: &[&str], at: &[usize]) -> Option<usize> {
        let m = self.mark_s(l);
        if m.is_empty() {
            return None;
        }
        let mut hits = at.iter().filter(|&&i| self.mark_s(a[i]) == m);
        let f = *hits.next()?;
        hits.next().is_none().then_some(f)
    }

    /// The side put the base line `b[x]`'s mark on another phase: the side line `a[y]`'s text is another base
    /// line's, or the side still has the base line's text on a line of its own.
    #[allow(clippy::too_many_arguments)]
    fn strayed(
        &self,
        b: &[&str],
        bp: &[usize],
        x: usize,
        a: &[&str],
        at: &[usize],
        y: usize,
    ) -> bool {
        let (tl, tr) = (self.text(b[x]), self.text(a[y]));
        tl != tr
            && (at.iter().any(|&k| k != y && self.text(a[k]) == tl)
                || bp.iter().any(|&k| k != x && self.text(b[k]) == tr))
    }

    /// One conflicted hunk: this side `o`, the base `b`, the other side `t`.
    fn settle(&mut self, o: &[&str], b: &[&str], t: &[&str]) {
        let (pair, used) = if self.board {
            (HashMap::new(), HashSet::new())
        } else {
            self.pairs(o, b, t)
        };
        let none = HashSet::new();
        let (cb, co, ct) = (
            self.count(b, &none),
            self.count(o, &none),
            self.count(t, &used),
        );
        self.keep_ours(o, b, t, &pair, (&cb, &co, &ct));
        self.add_theirs(t, &used, (&cb, &co, &ct));
    }

    /// The phases of `o` and `t` that stand for one base phase: this side's line to the other side's and the base's,
    /// and the other side's lines so paired.
    fn pairs(
        &self,
        o: &[&str],
        b: &[&str],
        t: &[&str],
    ) -> (HashMap<usize, (usize, usize)>, HashSet<usize>) {
        let phases = |v: &[&str]| {
            (0..v.len())
                .filter(|&i| boxc(v[i]).is_some())
                .collect::<Vec<_>>()
        };
        let (op, bp, tp) = (phases(o), phases(b), phases(t));
        let (mut bo, mut bt) = (vec![None; bp.len()], vec![None; bp.len()]);
        let (mut uo, mut ut) = (HashSet::new(), HashSet::new());
        let mut pair: HashMap<usize, (usize, usize)> = HashMap::new();
        let mut used = HashSet::new();
        for (k, &x) in bp.iter().enumerate() {
            if self.bymark(b[x], b, &bp).is_none() {
                continue;
            }
            if let Some(i) = self
                .bymark(b[x], o, &op)
                .filter(|&i| !self.strayed(b, &bp, x, o, &op, i))
            {
                bo[k] = Some(i);
                uo.insert(i);
            }
            if let Some(j) = self
                .bymark(b[x], t, &tp)
                .filter(|&j| !self.strayed(b, &bp, x, t, &tp, j))
            {
                bt[k] = Some(j);
                ut.insert(j);
            }
        }
        for (k, &x) in bp.iter().enumerate() {
            let i = bo[k].or_else(|| {
                op.iter()
                    .copied()
                    .find(|m| !pair.contains_key(m) && !uo.contains(m) && self.same(b[x], o[*m]))
            });
            let j = bt[k].or_else(|| {
                tp.iter()
                    .copied()
                    .find(|m| !used.contains(m) && !ut.contains(m) && self.same(b[x], t[*m]))
            });
            if let (Some(i), Some(j)) = (i, j) {
                pair.insert(i, (j, x));
                used.insert(j);
            }
        }
        (pair, used)
    }

    /// How many times each live line's bare text stands in `v`, the lines at `skip` left out.
    fn count(&self, v: &[&str], skip: &HashSet<usize>) -> Counts {
        let mut c: HashMap<String, i64> = HashMap::new();
        for (i, l) in v.iter().enumerate() {
            if live(l) && !skip.contains(&i) {
                *c.entry(self.bare(l)).or_default() += 1;
            }
        }
        c
    }

    /// This side's lines: a paired phase as [`Settle::better`] words it, less the lines the other side deleted.
    fn keep_ours(
        &mut self,
        o: &[&str],
        b: &[&str],
        t: &[&str],
        pair: &HashMap<usize, (usize, usize)>,
        (cb, co, ct): (&Counts, &Counts, &Counts),
    ) {
        let mut del: HashMap<&String, i64> = cb
            .keys()
            .map(|k| (k, (cnt(cb, k) - cnt(ct, k)).min(cnt(co, k))))
            .collect();
        self.dead = false;
        for (i, l) in o.iter().enumerate() {
            if let Some(&(j, x)) = pair.get(&i) {
                let w = self.better(l, t[j], b[x]);
                self.put(&w);
                continue;
            }
            let k = self.bare(l);
            let gone = live(&k) && del.get(&k).is_some_and(|&d| d > 0);
            if self.orphan(l, gone) || gone {
                if gone {
                    *del.get_mut(&k).unwrap() -= 1;
                }
                continue;
            }
            self.put(l);
        }
    }

    /// The other side's lines this side lacks, the paired ones (`used`) already in.
    fn add_theirs(
        &mut self,
        t: &[&str],
        used: &HashSet<usize>,
        (cb, co, ct): (&Counts, &Counts, &Counts),
    ) {
        let mut add: HashMap<&String, i64> = ct
            .keys()
            .map(|k| (k, cnt(ct, k) - cnt(cb, k).max(cnt(co, k))))
            .collect();
        self.dead = false;
        for (i, l) in t.iter().enumerate() {
            let k = self.bare(l);
            if !self.orphan(l, cnt(cb, &k) > cnt(co, &k))
                && !used.contains(&i)
                && live(&k)
                && add.get(&k).is_some_and(|&a| a > 0)
            {
                *add.get_mut(&k).unwrap() -= 1;
                if live(&self.prev) && (l.starts_with('#') || (i > 0 && !live(t[i - 1]))) {
                    self.put("");
                }
                self.put(l);
            }
        }
    }
}

/// The mark a pair prints: the one that differs from the base's `c`, else the one either has.
fn moved<'a>(a: &'a str, b: &'a str, c: &str) -> &'a str {
    if a == b || b.is_empty() || (b == c && !a.is_empty()) {
        return a;
    }
    if a.is_empty() || a == c || len(a) < len(b) {
        return b;
    }
    if len(a) > len(b) || a > b {
        a
    } else {
        b
    }
}

/// A diff3 output (`--marker-size=40`) with each conflicted hunk settled; None on an unclosed hunk.
pub fn settle_hunks(d3: &str, board: bool) -> Option<String> {
    let (lt, bar, eq, gt) = ["<", "|", "=", ">"].map(|c| c.repeat(40)).into();
    let mut st = Settle {
        board,
        out: String::new(),
        prev: String::new(),
        dead: false,
    };
    let (mut s, mut o, mut b, mut t) = (0, Vec::new(), Vec::new(), Vec::new());
    for l in lines(d3) {
        match s {
            0 if l.starts_with(&lt) => s = 1,
            1 if l.starts_with(&bar) => s = 2,
            1 | 2 if l == eq || l.strip_suffix('\r') == Some(&eq) => s = 3,
            3 if l.starts_with(&gt) => {
                st.settle(&o, &b, &t);
                (o, b, t) = (Vec::new(), Vec::new(), Vec::new());
                s = 0;
            }
            1 => o.push(l),
            2 => b.push(l),
            3 => t.push(l),
            _ => st.put(l),
        }
    }
    (s == 0).then_some(st.out)
}

/// The first `<!-- id:<id>` on a line: the id.
fn row_id(l: &str) -> Option<&str> {
    const PRE: &str = "<!-- id:";
    let mut from = 0;
    while let Some(i) = l[from..].find(PRE).map(|i| i + from) {
        let rest = &l[i + PRE.len()..];
        if let Some(n) = id_len(rest) {
            return Some(&rest[..n]);
        }
        from = i + 1;
    }
    None
}

/// `s` with each whole id `a` (no letter, digit or dash before it, no digit after) renamed `b`.
fn rename(s: &str, a: &str, b: &str) -> String {
    let (mut out, mut s) = (String::new(), s);
    while let Some(i) = s.find(a) {
        let pre = s[..i].chars().next_back();
        let post = s[i + a.len()..].chars().next();
        if !pre.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-')
            && !post.is_some_and(|c| c.is_ascii_digit())
        {
            out.push_str(&s[..i]);
            out.push_str(b);
        } else {
            out.push_str(&s[..i + a.len()]);
        }
        s = &s[i + a.len()..];
    }
    out + s
}

/// The project's folder, `<root>/projects/<lane>/<name>`, of a board path under any profile's root.
fn project_dir(path: &str) -> String {
    let Some(i) = path.find("/projects/") else {
        return path.to_string();
    };
    let r = &path[i + 10..];
    let mut parts = r.splitn(3, '/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(lane), Some(name), Some(_)) => format!("{}/projects/{lane}/{name}", &path[..i]),
        _ => path.to_string(),
    }
}

/// The highest `id:<code>-<n>` under the project dir at those revs, 0 if none.
fn proj_hi(ctx: &Ctx, code: &str, dir: &str, revs: &[String]) -> u64 {
    let pat = format!("id:{code}-[0-9]+");
    revs.iter()
        .filter_map(|r| ctx.text(&["grep", "-h", "-o", "-E", &pat, r, "--", dir], None))
        .flat_map(|t| {
            t.lines()
                .filter_map(|l| l.rsplit('-').next()?.parse().ok())
                .collect::<Vec<u64>>()
        })
        .max()
        .unwrap_or(0)
}

/// Each row's id and its line up to a tab, as the bash's tab-split id files held it.
fn row_ids(s: &str) -> Vec<(String, String)> {
    let first = |l: &str| l.split('\t').next().unwrap_or("").to_string();
    lines(s)
        .into_iter()
        .filter_map(|l| Some((row_id(l)?.to_string(), first(l))))
        .collect()
}

/// Step 1's clashes: the ids this side added that the other side added as another row (none on a version file).
fn clashes<'a>(
    path: &str,
    ib: &[(String, String)],
    io: &'a [(String, String)],
    it: &[(String, String)],
) -> Vec<&'a String> {
    if path.contains("/versions/") {
        return Vec::new();
    }
    let inb: HashSet<&String> = ib.iter().map(|x| &x.0).collect();
    let th: HashMap<&String, &String> = it.iter().map(|(i, l)| (i, l)).collect();
    io.iter()
        .filter(|(i, l)| !inb.contains(i) && th.get(i).is_some_and(|x| *x != l))
        .map(|x| &x.0)
        .collect()
}

/// The revs a new id must clear: HEAD and the merge's other tips (STORE_SYNC_MERGE_REF, else every remote master).
fn merge_revs(ctx: &Ctx, merge_ref: &str) -> Vec<String> {
    let mut revs = vec!["HEAD".to_string()];
    if merge_ref.is_empty() {
        let refs = ctx.text(
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/remotes/*/master",
            ],
            None,
        );
        revs.extend(
            refs.unwrap_or_default()
                .split_whitespace()
                .map(String::from),
        );
    } else {
        revs.extend(merge_ref.split_whitespace().map(String::from));
    }
    revs
}

/// Each clash's new id, (old, new); None when an id has no `<code>-<n>` form.
fn new_ids(
    ctx: &Ctx,
    path: &str,
    clash: &[&String],
    merge_ref: &str,
) -> Option<Vec<(String, String)>> {
    let proj = project_dir(path);
    let revs = merge_revs(ctx, merge_ref);
    let mut pairs: Vec<(String, String)> = Vec::new();
    for x in clash {
        let (code, num) = x.rsplit_once('-')?;
        let num: u64 = num.parse().ok()?;
        // A function of the old id and git's two tips, never of what a sibling file's run picked: hi plus how far
        // the old id sits past the merge base's highest, so two files of one project get different new ids.
        let hi = proj_hi(ctx, code, &proj, &revs);
        let mut base_hi = 0;
        if !merge_ref.is_empty() {
            if let Some(mb) = ctx.text(&["merge-base", "HEAD", merge_ref], None) {
                base_hi = proj_hi(ctx, code, &proj, &[mb]);
            }
        }
        let y = if base_hi > 0 && num > base_hi {
            format!("{code}-{}", hi + num - base_hi)
        } else {
            format!("{code}-{}", hi + 1 + pairs.len() as u64)
        };
        ctx.log(
            false,
            &format!("merge-board: {path}: {x} was taken on both hosts; this side's row is now {y} (its queue item follows once the merge lands)"),
        );
        pairs.push(((*x).clone(), y));
    }
    Some(pairs)
}

/// This side's text with each pair's id renamed on every line the base does not hold.
fn rename_ours(base: &str, ours: &str, pairs: &[(String, String)]) -> String {
    let kept: HashSet<&str> = lines(base).into_iter().collect();
    let mut renamed = String::new();
    for l in lines(ours) {
        let mut l = l.to_string();
        if !kept.contains(l.as_str()) {
            for (a, b) in pairs {
                l = rename(&l, a, b);
            }
        }
        renamed.push_str(&l);
        renamed.push('\n');
    }
    renamed
}

/// The board driver's three steps (module doc); the merged text, None for a conflict.
fn merge_board(ctx: &Ctx, b: &Path, o: &Path, t: &Path, path: &str) -> Option<Vec<u8>> {
    let read =
        |f: &Path| String::from_utf8_lossy(&std::fs::read(f).unwrap_or_default()).into_owned();
    let (base, ours, theirs) = (read(b), read(o), read(t));
    let (ib, io, it) = (row_ids(&base), row_ids(&ours), row_ids(&theirs));
    let clash = clashes(path, &ib, &io, &it);
    let merge_ref = std::env::var("STORE_SYNC_MERGE_REF").unwrap_or_default();
    let pairs = new_ids(ctx, path, &clash, &merge_ref)?;
    if !pairs.is_empty() {
        std::fs::write(o, rename_ours(&base, &ours, &pairs)).ok()?;
    }
    let merged = String::from_utf8_lossy(&settle_merge(b, o, t, true)?).into_owned();
    let (out, dups) = one_copy(&ib, &merged);
    for x in dups {
        ctx.log(
            false,
            &format!("merge-board: {path}: {x} stood twice after the merge; kept one copy"),
        );
    }
    Some(out.into_bytes())
}

/// A row line's box, lowercased: `x` in `- [X] ...`.
fn box_of(s: &str) -> Option<String> {
    let s = s.trim_start_matches([' ', '\t']);
    let mut c = s.strip_prefix("- [")?.chars();
    let b = c.next()?;
    (c.next() == Some(']')).then(|| b.to_lowercase().to_string())
}

/// The rows of a merged board: per line (its row, the copy, is the row line), per row how many copies, per copy
/// (changed from the base, its box, has a note).
struct Copies<'a> {
    who: Vec<Option<(&'a str, usize, bool)>>,
    k: HashMap<&'a str, usize>,
    copy: HashMap<(&'a str, usize), (bool, Option<String>, bool)>,
}

impl<'a> Copies<'a> {
    fn scan(ls: &'a [&'a str], basefirst: &HashMap<&str, &str>) -> Self {
        let mut c = Copies {
            who: Vec::new(),
            k: HashMap::new(),
            copy: HashMap::new(),
        };
        let (mut cur, mut curk): (Option<&str>, usize) = (None, 0);
        for l in ls {
            if let Some(id) = row_id(l) {
                cur = Some(id);
                curk = *c.k.entry(id).and_modify(|n| *n += 1).or_insert(1);
                let changed = basefirst.get(id) != Some(l);
                c.copy.insert((id, curk), (changed, box_of(l), false));
                c.who.push(Some((id, curk, true)));
            } else if l.starts_with([' ', '\t']) || l.is_empty() {
                c.who.push(cur.map(|x| (x, curk, false)));
                if let (false, Some(x)) = (l.is_empty(), cur) {
                    if let Some(e) = c.copy.get_mut(&(x, curk)) {
                        e.2 = true;
                    }
                }
            } else {
                cur = None;
                c.who.push(None);
            }
        }
        c
    }

    /// The copy each doubled row keeps: the changed one whose box moved most, a close above all; a row the base
    /// already held twice is left alone.
    fn pick(
        &self,
        basefirst: &HashMap<&str, &str>,
        bc: &HashMap<&str, usize>,
    ) -> HashMap<&'a str, usize> {
        let mut keep: HashMap<&str, usize> = HashMap::new();
        for (&id, &n) in &self.k {
            if n < 2 || bc.get(id).copied().unwrap_or(0) > 1 {
                continue;
            }
            let bb = basefirst.get(id).and_then(|l| box_of(l));
            let (mut best, mut kj) = (-1, 1);
            for j in 1..=n {
                let (changed, rb, _) = &self.copy[&(id, j)];
                if *changed {
                    let sc = i32::from(*rb != bb)
                        + i32::from(rb.as_deref() == Some("x") && bb.as_deref() != Some("x"));
                    if sc > best {
                        (best, kj) = (sc, j);
                    }
                }
            }
            keep.insert(id, kj);
        }
        keep
    }

    /// The text with only the kept copies, and the ids it cut.
    fn emit(&self, ls: &[&str], keep: &HashMap<&'a str, usize>) -> (String, Vec<String>) {
        let note = |id: &str, j: usize| self.copy.get(&(id, j)).is_some_and(|c| c.2);
        let (mut out, mut said) = (String::new(), Vec::new());
        for (i, l) in ls.iter().enumerate() {
            let Some((id, ord, row)) = self.who[i].filter(|w| keep.contains_key(w.0)) else {
                out.push_str(l);
                out.push('\n');
                continue;
            };
            let kj = keep[id];
            if ord != kj {
                if row && !said.iter().any(|s| s == id) {
                    said.push(id.to_string());
                }
                continue;
            }
            out.push_str(l);
            out.push('\n');
            // A settled hunk of two edits of one row puts its note after the last copy, which may be the dropped one.
            if row && !note(id, kj) {
                if let Some(j) = (1..=self.k[id]).find(|&j| j != kj && note(id, j)) {
                    for (m, x) in ls.iter().enumerate() {
                        if self.who[m] == Some((id, j, false)) {
                            out.push_str(x);
                            out.push('\n');
                        }
                    }
                }
            }
        }
        (out, said)
    }
}

/// Step 3: each id standing twice after the merge keeps one copy (module doc); the text and the ids it cut.
fn one_copy(ib: &[(String, String)], merged: &str) -> (String, Vec<String>) {
    let mut basefirst: HashMap<&str, &str> = HashMap::new();
    let mut bc: HashMap<&str, usize> = HashMap::new();
    for (i, l) in ib {
        basefirst.insert(i, l);
        *bc.entry(i).or_default() += 1;
    }
    let ls = lines(merged);
    let c = Copies::scan(&ls, &basefirst);
    let keep = c.pick(&basefirst, &bc);
    c.emit(&ls, &keep)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `store-sync merge-plan` on three texts: the merged text, None for a conflict.
    fn plan(b: &str, o: &str, t: &str) -> Option<String> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "merge-plan-test.{}.{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        let p = |n: &str, s: &str| {
            let f = d.join(n);
            std::fs::write(&f, s).unwrap();
            f
        };
        let (b, o, t) = (p("b", b), p("o", o), p("t", t));
        let r = settle_merge(&b, &o, &t, false).map(|m| String::from_utf8(m).unwrap());
        std::fs::remove_dir_all(&d).unwrap();
        r
    }

    /// The merge, less its last newline, as bats' `run cat` shows it.
    fn shown(b: &str, o: &str, t: &str) -> String {
        let m = plan(b, o, t).expect("settles");
        m.strip_suffix('\n').unwrap_or(&m).to_string()
    }

    /// The merge reads the same from either host.
    fn both(b: &str, x: &str, y: &str, want: &str) {
        assert_eq!(shown(b, x, y), want, "one way");
        assert_eq!(shown(b, y, x), want, "the other way");
    }

    #[test]
    fn a_phase_pairs_by_its_token_or_a_word_bounded_prefix_and_a_binary_side_settles_nothing() {
        assert_eq!(
            shown(
                "- [ ] P1 one\n- [ ] P2 two words\n",
                "- [ ] P1 one\n- [ ] P4 x\n",
                "- [x] P1 one (#1)\n- [ ] P2 two words\n"
            ),
            "- [x] P1 one (#1)\n- [ ] P4 x"
        );
        assert_eq!(
            shown(
                "- [-] P3 three: started\n- [ ] P4 x\n",
                "- [x] P3 three (#13)\n- [ ] P4 x\n",
                "- [x] P3 three (#13, live)\n"
            ),
            "- [x] P3 three (#13, live)"
        );
        assert_eq!(
            shown(
                "- [ ] P1 a\n- [ ] P10 b\n",
                "- [x] P1 a (#1)\n- [ ] P10 b\n- [ ] P11 c\n",
                "- [ ] P1 a\n- [x] P10 b (#10)\n"
            ),
            "- [x] P1 a (#1)\n- [x] P10 b (#10)\n- [ ] P11 c"
        );
        assert_eq!(
            shown(
                "- [ ] fix(x): do it\n",
                "- [x] fix(x): do it (#5)\n",
                "- [-] fix(x): do it: running\n"
            ),
            "- [x] fix(x): do it (#5)"
        );
        assert_eq!(
            shown(
                "## Results\n- P0\n",
                "## Results\n- P0\n- P1: mine\n",
                "## Results\n- P0\n- P5: a\n\n  detail\n"
            ),
            "## Results\n- P0\n- P1: mine\n- P5: a\n\n  detail"
        );
        assert_eq!(plan("a\0b", "a\0c", "a\0d"), None);
    }

    #[test]
    fn a_rewording_survives_the_other_sides_tick_and_a_crlf_plan_settles() {
        let base = "- [ ] P1 the long original description\n- [ ] P2 two\n";
        let (short, ticked2) = (
            "- [ ] P1 short\n- [ ] P2 two\n",
            "- [ ] P1 the long original description\n- [x] P2 two (#2)\n",
        );
        assert_eq!(
            shown(base, short, ticked2),
            "- [ ] P1 short\n- [x] P2 two (#2)"
        );
        assert_eq!(
            shown(base, ticked2, short),
            "- [ ] P1 short\n- [x] P2 two (#2)"
        );
        let ticked1 = "- [x] P1 the long original description\n- [ ] P2 two\n";
        assert_eq!(shown(base, short, ticked1), "- [x] P1 short\n- [ ] P2 two");
        assert_eq!(shown(base, ticked1, short), "- [x] P1 short\n- [ ] P2 two");
        assert_eq!(
            shown(
                base,
                short,
                "- [x] P1 the long original description (#1)\n- [ ] P2 two\n"
            ),
            "- [x] P1 the long original description (#1)\n- [ ] P2 two"
        );
        assert_eq!(
            shown(
                "- [ ] P1 a\r\n- [ ] P2 b\r\n",
                "- [x] P1 a (#1)\r\n- [ ] P2 b\r\n",
                "- [ ] P1 a\r\n- [x] P2 b (#2)\r\n"
            ),
            "- [x] P1 a (#1)\r\n- [x] P2 b (#2)\r"
        );
        assert_eq!(
            shown(
                "- [ ] fix x\r\n",
                "- [x] fix x (#5)\r\n",
                "- [-] fix x: running\r\n"
            ),
            "- [x] fix x (#5)\r"
        );
        assert_eq!(
            shown(
                "- [ ] P1 long words\r\n",
                "- [ ] P1 short\r\n",
                "- [x] P1 long words\r\n"
            ),
            "- [x] P1 short\r"
        );
    }

    #[test]
    fn a_row_mark_is_no_part_of_a_phases_text() {
        let (m, n) = ("<!-- row:ar-7 -->", "<!-- row:ar-12 -->");
        both(
            "- [ ] P1 the long words\n",
            &format!("- [ ] P1 the long words {m}\n"),
            "- [ ] P1 short\n",
            &format!("- [ ] P1 short {m}"),
        );
        both(
            "- [ ] P1 one\n",
            &format!("- [ ] P1 one {m}\n"),
            "- [x] P1 one (#1)\n",
            &format!("- [x] P1 one (#1) {m}"),
        );
        both(
            &format!("- [ ] P1 one {m}\n"),
            &format!("- [ ] P1 one {n}\n"),
            &format!("- [x] P1 one {m} (#1)\n"),
            &format!("- [x] P1 one (#1) {n}"),
        );
        both(
            &format!("- [ ] P1 one {m}\n- [ ] P2 b\n"),
            "- [ ] P1 two\n- [ ] P2 b\n",
            &format!("- [ ] P1 one {m}\n- [x] P2 b (#2)\n"),
            &format!("- [ ] P1 two {m}\n- [x] P2 b (#2)"),
        );
        both(
            &format!("- [ ] fix x {m}\n- [ ] fix y {n}\n"),
            &format!("- [ ] mend x {m}\n- [ ] fix y {n}\n"),
            &format!("- [ ] fix x {m}\n- [x] fix y {n} (#5)\n"),
            &format!("- [ ] mend x {m}\n- [x] fix y {n} (#5)"),
        );
    }

    #[test]
    fn a_row_mark_moves_with_its_phase_and_a_crlf_or_code_span_line_keeps_it() {
        let (m, n) = ("<!-- row:ar-7 -->", "<!-- row:ar-12 -->");
        both(
            "- [ ] fix x\n",
            &format!("- [ ] fix x {m}\n"),
            "- [ ] fix x: all of it\n",
            &format!("- [ ] fix x: all of it {m}"),
        );
        both(
            &format!("- [ ] P1 a {m}\n- [ ] P2 b\n"),
            &format!("- [ ] P1 a\n- [ ] P2 b {m}\n"),
            &format!("- [x] P1 a {m} (#1)\n- [ ] P2 b\n"),
            &format!("- [x] P1 a {m} (#1)\n- [ ] P2 b {m}"),
        );
        assert_eq!(
            shown(
                &format!("- [ ] P1 a {m}\n- [ ] P2 b {n}\n"),
                &format!("- [ ] P1 new\n- [ ] P2 a {m}\n- [ ] P3 b {n}\n"),
                &format!("- [x] P1 a {m}\n- [ ] P2 b {n}\n")
            ),
            format!("- [ ] P1 new\n- [x] P2 a {m}\n- [ ] P3 b {n}")
        );
        both(
            &format!("- [ ] P1 a {m}\n- [ ] P2 b {m}\n"),
            &format!("- [ ] P1 a {m}\n- [ ] P2 c {m}\n"),
            &format!("- [x] P1 a {m} (#1)\n- [ ] P2 b {m}\n"),
            &format!("- [x] P1 a {m} (#1)\n- [ ] P2 c {m}"),
        );
        both(
            "- [ ] P1 a\n- [ ] P2 b\n",
            "- [ ] P1 a\n",
            &format!("- [ ] P1 a {m}\n- [ ] P2 b {n}\n"),
            &format!("- [ ] P1 a {m}"),
        );
        both(
            "- [ ] P1 long words\r\n",
            &format!("- [ ] P1 long words {m}\r\n"),
            "- [ ] P1 short\r\n",
            &format!("- [ ] P1 short {m}\r"),
        );
        both(
            "- [ ] P1 write `<!-- row:ar-1 -->` last\n",
            &format!("- [ ] P1 write `<!-- row:ar-1 -->` last {m}\n"),
            "- [x] P1 write `<!-- row:ar-1 -->` last (#1)\n",
            &format!("- [x] P1 write `<!-- row:ar-1 -->` last (#1) {m}"),
        );
    }

    #[test]
    fn an_unclosed_hunk_is_an_error() {
        let lt = "<".repeat(40);
        assert_eq!(settle_hunks(&format!("a\n{lt} x\nb\n"), false), None);
        assert_eq!(settle_hunks("a\nb\n", false).as_deref(), Some("a\nb\n"));
    }

    #[test]
    fn board_mode_drops_a_removed_rows_note_and_keeps_an_append() {
        let (lt, bar, eq, gt) = ["<", "|", "=", ">"].map(|c| c.repeat(40)).into();
        // This side removed the row and its note; the other side appended a line beside them.
        let d3 = format!("{lt} o\n{bar} b\n- [ ] gone <!-- id:ar-1 -->\n  its note\n{eq}\n- [ ] gone <!-- id:ar-1 -->\n  its note\n- [ ] new <!-- id:ar-2 -->\n{gt} t\n");
        assert_eq!(
            settle_hunks(&d3, true).as_deref(),
            Some("- [ ] new <!-- id:ar-2 -->\n")
        );
    }

    #[test]
    fn a_whole_id_renames_and_a_longer_or_prefixed_one_does_not() {
        assert_eq!(
            rename("x #after/ar-5 ar-50 xar-5 ar-5", "ar-5", "ar-9"),
            "x #after/ar-9 ar-50 xar-5 ar-9"
        );
        assert_eq!(row_id("- [ ] a <!-- id:ar-12 x -->"), Some("ar-12"));
        assert_eq!(row_id("- [ ] a <!-- id:AR-1 -->"), None);
    }

    #[test]
    fn the_project_dir_is_lane_and_name_under_any_root() {
        assert_eq!(
            project_dir("lab/projects/current/agent-runtime/README.md"),
            "lab/projects/current/agent-runtime"
        );
        assert_eq!(
            project_dir("lab/bnb/projects/c/x/versions/v1.md"),
            "lab/bnb/projects/c/x"
        );
        assert_eq!(project_dir("outbox.md"), "outbox.md");
    }

    #[test]
    fn a_row_twice_keeps_the_copy_whose_box_moved_to_a_close() {
        let ib = vec![("ar-1".to_string(), "- [ ] a <!-- id:ar-1 -->".to_string())];
        let merged = "- [-] a started <!-- id:ar-1 -->\n- [x] a <!-- id:ar-1 -->\n  note\nend\n";
        let (out, dups) = one_copy(&ib, merged);
        assert_eq!(out, "- [x] a <!-- id:ar-1 -->\n  note\nend\n");
        assert_eq!(dups, vec!["ar-1"]);
        // The kept copy has no note: the dropped copy's note follows it.
        let merged = "- [x] a <!-- id:ar-1 -->\n- [ ] a edited <!-- id:ar-1 -->\n  note\n";
        assert_eq!(
            one_copy(&ib, merged).0,
            "- [x] a <!-- id:ar-1 -->\n  note\n"
        );
    }
}
