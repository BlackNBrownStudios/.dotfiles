//! The pure parts of set.sh and settle.sh as store ops: what `set` accepts for a field (`set-check`),
//! the order `place` writes (`place-step`, `place-plan`), which items an attribution credits
//! (`credit-of`) and which queued items follow a returned one (`chain-of`). The bash verbs call them
//! through one-line wrappers until they are ported whole (the strangler seam of P4 to P85).
//!
//! Exit: 0 done (the answer on stdout, none when there is none); 1 a refusal as die said it
//! (`agent-queue: <why>` on stderr) or a map that cannot be read; 64 a bad call.

use super::addops::{die, map};
use super::cli::EX_NO;
use super::{hold, store, writers};
use crate::call::Call;
use crate::json::{self, Value};
use std::io::Read;
use std::path::Path;

/// The ops and their own flags.
pub const OPS: [(&str, &[&str]); 5] = [
    ("set-check", &[]),
    ("place-step", &["--slug", "--mode"]),
    ("place-plan", &["--slug", "--after"]),
    ("credit-of", &["--map", "--project"]),
    ("chain-of", &["--slug", "--file"]),
];

fn stdin() -> String {
    let mut s = String::new();
    // An unreadable stdin reads as empty, as `jq -R` over a closed one did.
    let _ = std::io::stdin().read_to_string(&mut s);
    s
}

/// A comma or space list as its words, each once, joined by single spaces (word_list).
fn words(v: &str) -> String {
    super::takes::word_list(v).join(" ")
}

fn all_words(v: &str, ok: impl Fn(&str) -> bool) -> bool {
    let w = words(v);
    w.is_empty() || w.split(' ').all(ok)
}

fn hex(w: &str) -> bool {
    !w.is_empty()
        && w.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `<session id>=<owner>/<repo>#<N>`, as the bash `[^= ]+=[^# ]+/[^# ]+#[0-9]+` read a word.
fn landed_pair(w: &str) -> bool {
    let Some((who, rest)) = w.split_once('=') else {
        return false;
    };
    let Some((repo, n)) = rest.rsplit_once('#') else {
        return false;
    };
    let b = repo.as_bytes();
    !who.is_empty()
        && !n.is_empty()
        && n.bytes().all(|c| c.is_ascii_digit())
        && !repo.contains('#')
        && b.len() >= 3
        && b[1..b.len() - 1].contains(&b'/')
}

/// A UTC time written `YYYY-MM-DDTHH:MM:SSZ` that is a real date: what `date -u -d` prints back as it
/// was read (the round trip proves_at asks for).
fn utc_time(v: &str) -> bool {
    let b = v.as_bytes();
    if b.len() != 20 || !v.is_ascii() {
        return false;
    }
    let shape = b"dddd-dd-ddTdd:dd:ddZ";
    if !b.iter().zip(shape).all(|(c, s)| {
        if *s == b'd' {
            c.is_ascii_digit()
        } else {
            c == s
        }
    }) {
        return false;
    }
    let n = |i: usize, j: usize| v[i..j].parse::<u32>().unwrap_or(99);
    let (y, mo, d) = (n(0, 4), n(5, 7), n(8, 10));
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match mo {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    (1..=days).contains(&d) && n(11, 13) < 24 && n(14, 16) < 60 && n(17, 19) < 60
}

/// The refusal for one `key=value` of a set, as cmd_set's checks said it; None for a pass. A key with
/// no rule here passes (the rest are cmd_set's, which reads the forge, the item and the registry).
pub fn check_field(key: &str, raw: &str) -> Option<String> {
    let bad = |what: &str| Some(format!("{key} is {what}, not {raw}"));
    let word = |ok: &[&str]| ok.contains(&raw);
    match key {
        "phases" if !all_words(raw, |w| w.bytes().all(|c| c.is_ascii_digit())) => {
            bad("plan checklist numbers such as 3 4")
        }
        "merged" if !all_words(raw, hex) => bad("the merge commit sha of each PR in pr:"),
        "landed_by" if !all_words(raw, landed_pair) => Some(format!(
            "landed_by is <session id>=<owner>/<repo>#<N> per PR, not {raw}"
        )),
        "proves_at" if !raw.is_empty() && !utc_time(raw) => {
            bad("a UTC time such as 2026-11-22T12:00:00Z")
        }
        "review_fix" if !word(&["", "none", "small"]) => bad("none or small"),
        "verdict" if !word(&["", "pass", "fail"]) => bad("pass or fail"),
        "verdict_head" if !(raw.is_empty() || (7..=40).contains(&raw.len()) && hex(raw)) => {
            bad("the commit sha the verdict reviewed")
        }
        "owner" if !word(&["", "agent", "human"]) => bad("agent or human"),
        "effort" if !raw.bytes().all(|c| c.is_ascii_lowercase()) => {
            bad("a word such as medium or high")
        }
        "overlaps" if !overlaps_slug(raw) => bad("one item slug, or empty to clear it"),
        _ => None,
    }
}

/// `^([a-z0-9][a-z0-9.-]*)?$`.
fn overlaps_slug(v: &str) -> bool {
    let mut b = v.bytes();
    match b.next() {
        None => true,
        Some(c) => {
            (c.is_ascii_lowercase() || c.is_ascii_digit())
                && b.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.' || c == b'-')
        }
    }
}

/// `set-check <key=value>...`: the first field whose value the set refuses; exit 1 saying why.
fn op_set_check(c: &Call) -> Result<i32, String> {
    for kv in &c.words {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        if let Some(why) = check_field(k, v) {
            return Ok(die(why));
        }
    }
    Ok(0)
}

/// One item of a queue snapshot, as `place` reads it.
pub struct Row {
    slug: String,
    red: bool,
    pos: Option<u64>,
}

/// `tags` as a space-separated text: an array joined by spaces, a string whole (jq's `tostring` of
/// either).
fn tags_text(v: &Value) -> String {
    match v {
        Value::Arr(a) => a.iter().map(json::join_cell).collect::<Vec<_>>().join(" "),
        Value::Null | Value::Bool(false) => String::new(),
        v => v.text(),
    }
}

/// `pos` when it reads `^[0-9]+$` as jq's `tostring` shows it (`(.pos // "")`).
fn pos_of(v: &Value) -> Option<u64> {
    let t = match v {
        Value::Null | Value::Bool(false) => return None,
        v => v.text(),
    };
    // A digit string too long for u64 is still placed, as the jq `^[0-9]+$` test read it.
    (!t.is_empty() && t.bytes().all(|b| b.is_ascii_digit())).then(|| t.parse().unwrap_or(u64::MAX))
}

fn rows(snap: &str) -> Result<Vec<Row>, String> {
    let v = json::parse(snap).ok_or("could not read the queue")?;
    Ok(v.items()
        .iter()
        .map(|i| Row {
            slug: i.at("slug").text(),
            red: tags_text(i.at("tags"))
                .split_whitespace()
                .any(|t| t == "red"),
            pos: pos_of(i.at("pos")),
        })
        .collect())
}

fn queued<'a>(rows: &'a [Row], slug: &str) -> Result<&'a Row, String> {
    rows.iter()
        .find(|r| r.slug == slug)
        .ok_or(format!("nothing queued with slug {slug}"))
}

/// place_step_target: the slug to drop `slug` after to move it one step (`--up` or `--down`), or
/// `@first`, `@stay` (already at that end) or `@red` (a red keeps its own place). The slugs a red
/// does not head, in queue order: a step never passes a red.
pub fn step_target(rows: &[Row], slug: &str, mode: &str) -> Result<String, String> {
    queued(rows, slug)?;
    let order: Vec<&str> = rows
        .iter()
        .filter(|r| !r.red)
        .map(|r| r.slug.as_str())
        .collect();
    let Some(i) = order.iter().position(|s| *s == slug) else {
        return Ok("@red".into());
    };
    Ok(if mode == "--up" {
        match i {
            0 => "@stay".into(),
            1 => "@first".into(),
            _ => order[i - 2].into(),
        }
    } else if i + 1 == order.len() {
        "@stay".into()
    } else {
        order[i + 1].into()
    })
}

/// The `pos` each item that changes takes when `slug` goes after `after` (first when it is empty):
/// the placed items and the ones ahead of the target, renumbered 1..n; a red is never pinned.
pub fn place_plan(rows: &[Row], slug: &str, after: &str) -> Result<Vec<(String, usize)>, String> {
    let me = queued(rows, slug)?;
    if me.red {
        return Err(format!("{slug} is red: a red item keeps its own place"));
    }
    if !after.is_empty() {
        queued(rows, after)?;
    }
    let rest: Vec<&Row> = rows.iter().filter(|r| r.slug != slug).collect();
    let at = (!after.is_empty())
        .then(|| rest.iter().position(|r| r.slug == after))
        .flatten();
    let ahead = |k: usize| at.is_some_and(|i| k <= i);
    let mut before: Vec<&str> = Vec::new();
    let mut behind: Vec<&str> = Vec::new();
    for (k, r) in rest.iter().enumerate() {
        if r.red || !(r.pos.is_some() || ahead(k)) {
            continue;
        }
        if ahead(k) {
            before.push(&r.slug);
        } else {
            behind.push(&r.slug);
        }
    }
    let mut order = before;
    order.push(slug);
    order.extend(behind);
    let cur = |s: &str| {
        rows.iter()
            .rev()
            .find(|r| r.slug == s)
            .and_then(|r| r.pos)
            .unwrap_or(0)
    };
    Ok(order
        .iter()
        .enumerate()
        .filter(|(i, s)| cur(s) != (*i as u64) + 1)
        .map(|(i, s)| (s.to_string(), i + 1))
        .collect())
}

fn op_place_step(c: &Call) -> Result<i32, String> {
    let rows = rows(&stdin())?;
    match step_target(&rows, c.need("--slug")?, c.need("--mode")?) {
        Ok(t) => {
            println!("{t}");
            Ok(0)
        }
        Err(e) => Ok(die(e)),
    }
}

fn op_place_plan(c: &Call) -> Result<i32, String> {
    let rows = rows(&stdin())?;
    match place_plan(&rows, c.need("--slug")?, c.need("--after")?) {
        Ok(plan) => {
            plan.iter().for_each(|(s, p)| println!("{s} {p}"));
            Ok(0)
        }
        Err(e) => Ok(die(e)),
    }
}

/// credit_of: the project that owns the most of `paths` among the registry projects whose tracker
/// names the same repo as `project`'s (empty on a tie), and every project owning any, sorted. A path is
/// a project's when it is under the tracker's `path`, else when one of its directories is named after
/// the project. None when no path matches.
pub fn credit_of(
    reg: &project_map::Registry,
    project: &str,
    paths: &str,
) -> Option<(String, String)> {
    let repo = reg
        .tracker(project)
        .and_then(|t| t.get("repo"))
        .and_then(|r| r.as_str())
        .unwrap_or(project);
    let cands: Vec<(&str, String)> = reg
        .trackers()
        .filter(|(_, t)| t.get("repo").and_then(|r| r.as_str()) == Some(repo))
        .filter_map(|(k, t)| {
            let p = t
                .get("path")
                .and_then(|p| p.as_str())
                .filter(|p| !p.is_empty())?;
            Some((k, format!("{}/", p.strip_suffix('/').unwrap_or(p))))
        })
        .collect();
    let mut count: Vec<(&str, usize)> = Vec::new();
    for f in paths.lines().filter(|l| !l.is_empty()) {
        let under: Vec<&str> = cands
            .iter()
            .filter(|(_, d)| f.starts_with(d.as_str()))
            .map(|(k, _)| *k)
            .collect();
        let owners: Vec<&str> = if under.is_empty() {
            let dirs: Vec<&str> = f.split('/').collect();
            let dirs = &dirs[..dirs.len() - 1];
            cands
                .iter()
                .filter(|(k, _)| dirs.contains(k))
                .map(|(k, _)| *k)
                .collect()
        } else {
            under
        };
        for k in owners {
            match count.iter_mut().find(|(o, _)| *o == k) {
                Some((_, n)) => *n += 1,
                None => count.push((k, 1)),
            }
        }
    }
    if count.is_empty() {
        return None;
    }
    count.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let win = if count.len() > 1 && count[0].1 == count[1].1 {
        ""
    } else {
        count[0].0
    };
    let mut keys: Vec<&str> = count.iter().map(|(k, _)| *k).collect();
    keys.sort_unstable();
    Some((win.to_string(), keys.join(" ")))
}

fn op_credit_of(c: &Call) -> Result<i32, String> {
    let Some(reg) = map(c) else {
        return Ok(EX_NO);
    };
    if let Some((win, touches)) = credit_of(&reg, c.need("--project")?, &stdin()) {
        println!("{win}\t{touches}");
    }
    Ok(0)
}

/// chain_of: the item and every queued item after: it, transitively, the item first, as
/// `<slug>\t<file>` lines: what a return takes with it.
pub fn chain_of(queued_dir: &Path, slug: &str, file: &str) -> Vec<(String, String)> {
    let mut chain = vec![(slug.to_string(), file.to_string())];
    let items = store::items_in(queued_dir);
    let mut i = 0;
    while i < chain.len() {
        let s = chain[i].0.clone();
        i += 1;
        for g in &items {
            let g = g.display().to_string();
            if !writers::waits_on(&g, &s) {
                continue;
            }
            let name = hold::head(&g, "slug");
            if !chain.iter().any(|(c, _)| *c == name) {
                chain.push((name, g));
            }
        }
    }
    chain
}

fn op_chain_of(c: &Call) -> Result<i32, String> {
    let dir = Path::new(c.need("--dir")?).join("queued");
    for (s, f) in chain_of(&dir, c.need("--slug")?, c.need("--file")?) {
        println!("{s}\t{f}");
    }
    Ok(0)
}

/// The op `c` names, none when it is not one of these.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if let Err(e) = c.owned(&OPS)? {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "set-check" => op_set_check(c),
        "place-step" => op_place_step(c),
        "place-plan" => op_place_plan(c),
        "credit-of" => op_credit_of(c),
        "chain-of" => op_chain_of(c),
        _ => unreachable!("OPS lists every op"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::writers::fixture::{item, world};
    use crate::test_util::{write, Scratch};

    fn snap(items: &[(&str, &str, &str)]) -> Vec<Row> {
        let body: Vec<String> = items
            .iter()
            .map(|(s, t, p)| {
                let pos = if p.is_empty() {
                    String::new()
                } else {
                    format!(",\"pos\":{p}")
                };
                format!("{{\"slug\":\"{s}\",\"tags\":\"{t}\"{pos}}}")
            })
            .collect();
        rows(&format!("[{}]", body.join(","))).unwrap()
    }

    #[test]
    fn fields_pass_as_cmd_set_said() {
        for (k, v) in [
            ("phases", ""),
            ("phases", "3 4"),
            ("phases", "3,4"),
            ("merged", "abc123 0f"),
            (
                "landed_by",
                "sid-1=BlackNBrownStudios/.dotfiles#5415 s2=o/r#1",
            ),
            ("landed_by", ""),
            ("proves_at", ""),
            ("proves_at", "2026-11-22T12:00:00Z"),
            ("proves_at", "2028-02-29T00:00:00Z"),
            ("review_fix", "none"),
            ("review_fix", ""),
            ("verdict", "pass"),
            ("verdict_head", "abcdef0"),
            ("verdict_head", ""),
            ("owner", "human"),
            ("effort", "medium"),
            ("effort", ""),
            ("overlaps", "a-b.c1"),
            ("overlaps", ""),
            ("title", "anything"),
            ("pr", "not a pr here"),
        ] {
            assert_eq!(check_field(k, v), None, "{k}={v}");
        }
    }

    #[test]
    fn fields_fail_with_the_words_cmd_set_said() {
        for (k, v, why) in [
            (
                "phases",
                "3 x",
                "phases is plan checklist numbers such as 3 4, not 3 x",
            ),
            (
                "merged",
                "ABC",
                "merged is the merge commit sha of each PR in pr:, not ABC",
            ),
            (
                "merged",
                "o/r#1",
                "merged is the merge commit sha of each PR in pr:, not o/r#1",
            ),
            (
                "landed_by",
                "s=o#1",
                "landed_by is <session id>=<owner>/<repo>#<N> per PR, not s=o#1",
            ),
            (
                "landed_by",
                "s=o/#1",
                "landed_by is <session id>=<owner>/<repo>#<N> per PR, not s=o/#1",
            ),
            (
                "landed_by",
                "=o/r#1",
                "landed_by is <session id>=<owner>/<repo>#<N> per PR, not =o/r#1",
            ),
            (
                "landed_by",
                "s=o/r#x",
                "landed_by is <session id>=<owner>/<repo>#<N> per PR, not s=o/r#x",
            ),
            (
                "landed_by",
                "s=o/r#1 junk",
                "landed_by is <session id>=<owner>/<repo>#<N> per PR, not s=o/r#1 junk",
            ),
            (
                "proves_at",
                "2026-11-31T00:00:00Z",
                "proves_at is a UTC time such as 2026-11-22T12:00:00Z, not 2026-11-31T00:00:00Z",
            ),
            (
                "proves_at",
                "2027-02-29T00:00:00Z",
                "proves_at is a UTC time such as 2026-11-22T12:00:00Z, not 2027-02-29T00:00:00Z",
            ),
            (
                "proves_at",
                "2026-11-22 12:00",
                "proves_at is a UTC time such as 2026-11-22T12:00:00Z, not 2026-11-22 12:00",
            ),
            (
                "proves_at",
                "2026-11-22T24:00:00Z",
                "proves_at is a UTC time such as 2026-11-22T12:00:00Z, not 2026-11-22T24:00:00Z",
            ),
            ("review_fix", "big", "review_fix is none or small, not big"),
            ("verdict", "maybe", "verdict is pass or fail, not maybe"),
            (
                "verdict_head",
                "abc",
                "verdict_head is the commit sha the verdict reviewed, not abc",
            ),
            ("owner", "bot", "owner is agent or human, not bot"),
            (
                "effort",
                "High",
                "effort is a word such as medium or high, not High",
            ),
            (
                "overlaps",
                "A",
                "overlaps is one item slug, or empty to clear it, not A",
            ),
            (
                "overlaps",
                "-a",
                "overlaps is one item slug, or empty to clear it, not -a",
            ),
        ] {
            assert_eq!(check_field(k, v).as_deref(), Some(why), "{k}={v}");
        }
        // 41 hex characters is no sha, 40 is.
        assert!(check_field("verdict_head", &"a".repeat(40)).is_none());
        assert!(check_field("verdict_head", &"a".repeat(41)).is_some());
    }

    #[test]
    fn a_step_moves_one_place_over_the_items_a_red_does_not_head() {
        let q = snap(&[
            ("a", "", ""),
            ("r", "x red", ""),
            ("b", "", ""),
            ("c", "", ""),
        ]);
        let t = |s: &str, m: &str| step_target(&q, s, m).unwrap();
        assert_eq!(t("a", "--up"), "@stay");
        assert_eq!(t("b", "--up"), "@first");
        assert_eq!(t("c", "--up"), "a");
        assert_eq!(t("a", "--down"), "b");
        assert_eq!(t("c", "--down"), "@stay");
        assert_eq!(t("r", "--down"), "@red");
        assert_eq!(
            step_target(&q, "zz", "--up"),
            Err("nothing queued with slug zz".into())
        );
    }

    #[test]
    fn a_place_renumbers_only_the_items_whose_number_changes() {
        // Nothing placed: --first pins the one item at 1.
        let q = snap(&[("a", "", ""), ("b", "", ""), ("c", "", "")]);
        assert_eq!(place_plan(&q, "c", "").unwrap(), vec![("c".into(), 1)]);
        // A drop after an unplaced row pins each item up to that row too.
        assert_eq!(
            place_plan(&q, "c", "a").unwrap(),
            vec![("a".into(), 1), ("c".into(), 2)]
        );
        // Placed items keep their dragged order behind the new one; unchanged numbers are not written.
        let q = snap(&[("a", "", "1"), ("b", "", "2"), ("c", "", "")]);
        assert_eq!(
            place_plan(&q, "c", "a").unwrap(),
            vec![("c".into(), 2), ("b".into(), 3)]
        );
        // A red is never pinned, and cannot be placed.
        let q = snap(&[("r", "red", ""), ("a", "", ""), ("b", "", "")]);
        assert_eq!(
            place_plan(&q, "b", "a").unwrap(),
            vec![("a".into(), 1), ("b".into(), 2)]
        );
        assert_eq!(
            place_plan(&q, "r", "").unwrap_err(),
            "r is red: a red item keeps its own place"
        );
        assert_eq!(
            place_plan(&q, "b", "nope").unwrap_err(),
            "nothing queued with slug nope"
        );
        // A pos read as a number or as digits in a string both count as placed.
        let q = rows(r#"[{"slug":"a","pos":"4"},{"slug":"b","pos":4},{"slug":"c","pos":"x"}]"#)
            .unwrap();
        assert_eq!(
            q.iter().map(|r| r.pos).collect::<Vec<_>>(),
            vec![Some(4), Some(4), None]
        );
    }

    fn registry(s: &Scratch) -> project_map::Registry {
        let f = s.0.join("map.json");
        write(
            &f,
            r#"{"trackers":{
              "game":{"repo":"g"},
              "arena":{"repo":"g","path":"Assets/Arena/"},
              "level":{"repo":"g","path":"Assets/Level"},
              "app":{"repo":"a","path":"app/"},
              "_comment":"text"}}"#,
        );
        project_map::Registry::from_path(&f).unwrap()
    }

    #[test]
    fn credit_goes_to_the_project_owning_the_most_paths() {
        let s = Scratch::new("setops-credit");
        let r = registry(&s);
        let c = |p: &str, paths: &str| credit_of(&r, p, paths);
        assert_eq!(
            c(
                "game",
                "Assets/Arena/A.cs\nAssets/Arena/B.cs\nAssets/Level/L.cs\nAssets/Shared/S.cs\n"
            ),
            Some(("arena".into(), "arena level".into()))
        );
        // A tie has no winner; every project owning any is a touch.
        assert_eq!(
            c("game", "Assets/Arena/A.cs\nAssets/Level/L.cs"),
            Some(("".into(), "arena level".into()))
        );
        assert_eq!(
            c("game", "Assets/Shared/S.cs\nAssets/LevelEditor/E.cs\n"),
            None
        );
        // Outside every path, a directory named after the project is its own.
        assert_eq!(
            c(
                "game",
                "store/arena/listing.json\nstore/arena/art.png\nAssets/Level/L.cs\ndocs/x/arena.md"
            ),
            Some(("arena".into(), "arena level".into()))
        );
        // A file's own name is no directory.
        assert_eq!(c("game", "docs/arena"), None);
        // Another repo's project is no candidate, and an unknown project is its own repo.
        assert_eq!(c("app", "Assets/Level/L.cs"), None);
        assert_eq!(c("nobody", "Assets/Level/L.cs"), None);
    }

    #[test]
    fn a_return_takes_the_queued_items_after_it_transitively() {
        let s = Scratch::new("setops-chain");
        let w = world(&s);
        let a = item(&w, "queued", "a", "after: root\n");
        let b = item(&w, "queued", "b", "after: a\n");
        let c = item(&w, "queued", "c", "after: b x\n");
        item(&w, "queued", "d", "after: other\n");
        // e waits on root and on c: it joins once, in the first round.
        let e = item(&w, "queued", "e", "after: c root\n");
        let got = chain_of(&w.dir.join("queued"), "root", "root.md");
        let slugs: Vec<&str> = got.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(slugs, ["root", "a", "e", "b", "c"]);
        assert_eq!(got[1].1, a);
        assert_eq!(got[2].1, e);
        assert_eq!(got[3].1, b);
        assert_eq!(got[4].1, c);
    }
}
