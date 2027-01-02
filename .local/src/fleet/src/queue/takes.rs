//! The rows an item takes besides its own (`takes:`), and how its board rows record its state: a
//! `--takes` value resolved to open rows, an add's takes checked against the items that already
//! work them, `notes ptask run|start` on its row and each taken one (mark_row), and the shape
//! signature of a row (shape_sig). Also slugify, the slug an add derives from a title. The native
//! verbs call them in process (addrun.rs, moveverbs.rs, setlink.rs).

use super::hold;
use super::planscan;
use super::story::{self, Notes};
use fleet_base::json::{self, Value};

/// The cap on a slug derived from a title, slugify's default.
pub const SLUG_TEXT_MAX: usize = 40; // limit(size): one slug cut from a title, the length every queue tool and test reads back
/// The cap on an explicit --slug, a join key a caller looks up by (fleet-dispatch validate's
/// validate-<item>-<head8>), so it comes back whole: only a filename-safe length.
pub const SLUG_MAX: usize = 200; // limit(size): one explicit slug, kept filename-safe; no work waits on it

/// slugify: the first line as a slug, ASCII lowercase, each other byte a `-`, runs of `-` squeezed
/// and one cut from each end, then cut to `max` bytes with a trailing `-` dropped.
pub fn slugify(text: &str, max: usize) -> String {
    let first = text.split('\n').next().unwrap_or("");
    let mut s = String::new();
    for b in first.bytes() {
        let c = b.to_ascii_lowercase();
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() {
            c as char
        } else {
            '-'
        };
        if !(c == '-' && s.ends_with('-')) {
            s.push(c);
        }
    }
    let s = s.strip_prefix('-').unwrap_or(&s);
    let s = s.strip_suffix('-').unwrap_or(s);
    let s = &s[..s.len().min(max)];
    s.strip_suffix('-').unwrap_or(s).to_string()
}

/// word_list: a comma or space list as its words, each once, in first-seen order.
pub fn word_list(v: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in v.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
        if !w.is_empty() && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// Whether `id` reads `[<board>:]<code>-<N>`: `^([a-z0-9_-]+:)?[a-z0-9]+-[0-9]+$`.
fn row_word(id: &str) -> bool {
    let key = match id.split_once(':') {
        Some((b, k)) => {
            let board_ok = !b.is_empty()
                && b.bytes().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-'
                });
            if !board_ok {
                return false;
            }
            k
        }
        None => id,
    };
    let Some((code, n)) = key.split_once('-') else {
        return false;
    };
    !code.is_empty()
        && code
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && !n.is_empty()
        && n.bytes().all(|c| c.is_ascii_digit())
}

/// What takes_resolve found: the rows as `<board>:<id>` in the order named, and the refusal that
/// stopped it, if one did (rows named before it stay found).
#[derive(Debug, Default, PartialEq)]
pub struct Resolved {
    pub rows: Vec<String>,
    pub err: Option<String>,
}

/// takes_resolve: each word of `ids` as the one open or started row of that id on a board
/// (`<board>:<id>`, or a bare `<code>-<N>` on whichever board holds it). A word that names no such row,
/// or two, is a refusal; `lenient` leaves it out instead and counts only an open row, not one already
/// started: a plan phase's rows that a landing closed or someone works. It counts a row in Waiting too,
/// whose gates then hold the item (gate::Taken) and which its landing closes, but not one another phase
/// left on the board runs on (planscan::is_taken, ar-11151).
pub fn takes_resolve(n: &dyn Notes, ids: &str, lenient: bool) -> Resolved {
    let mut r = Resolved::default();
    if !n.present() {
        r.err = Some("--takes: no notes on PATH".into());
        return r;
    }
    let feed = if lenient {
        story::board_waiting(n)
    } else {
        story::board_all(n)
    };
    let Some(feed) = feed else {
        r.err = Some("--takes: notes board --json failed, so no row is known".into());
        return r;
    };
    for id in word_list(ids) {
        let id = id.to_lowercase();
        if !row_word(&id) {
            r.err = Some(format!(
                "takes names rows as <board>:<id> or <code>-<N>, not {id}"
            ));
            return r;
        }
        let (p, k) = id.split_once(':').unwrap_or(("", &id));
        let mut boards: Vec<&str> = feed
            .at("rows")
            .items()
            .iter()
            .filter(|row| {
                row.at("id").as_str() == Some(k)
                    && match row.at("state").as_str() {
                        Some("open") => !(lenient && planscan::is_taken(row)),
                        Some("doing") => !lenient,
                        _ => false,
                    }
            })
            .filter_map(|row| row.at("project").as_str())
            .filter(|b| p.is_empty() || *b == p)
            .collect();
        boards.sort_unstable();
        boards.dedup();
        match boards[..] {
            [b] => r.rows.push(format!("{b}:{k}")),
            _ if lenient => {}
            _ => {
                let on = if p.is_empty() {
                    String::new()
                } else {
                    format!(" (on {p})")
                };
                r.err = Some(format!("takes {id}: not one open row on any board{on}"));
                return r;
            }
        }
    }
    r
}

/// The live item that works a row, as live_owner names it: none when no item does (or the queue lock
/// stayed busy, as live_owner's empty `$(...)` read), `Err` a queue that could not be read.
pub type Owner<'a> = &'a dyn Fn(&str) -> Result<Option<String>, String>;

/// add_takes: an add's `--takes` resolved strictly, each row refused when another live item works
/// it, then a plan phase's takes resolved leniently with each owned row left out. `Err` is a refusal
/// the add dies on; `Ok` is the rows, each once, and the warnings the lenient resolve printed.
pub fn add_takes(
    n: &dyn Notes,
    owner: Owner,
    takes: &str,
    item_takes: &str,
) -> Result<(Vec<String>, Vec<String>), Refusal> {
    let mut rows: Vec<String> = Vec::new();
    let mut warn = Vec::new();
    if !takes.is_empty() {
        let r = takes_resolve(n, takes, false);
        if let Some(e) = r.err {
            return Err(Refusal::Die(e));
        }
        for t in r.rows {
            if let Some(own) = owner(&t).map_err(Refusal::Stop)? {
                let id = t.split_once(':').map_or(t.as_str(), |(_, k)| k);
                return Err(Refusal::Die(format!(
                    "--takes {id}: {own} already works that row; to take it over: agent-queue claim {own}"
                )));
            }
            rows.push(t);
        }
    }
    if !item_takes.is_empty() {
        let r = takes_resolve(n, item_takes, true);
        warn.extend(r.err.map(|e| format!("agent-queue: {e}")));
        for t in r.rows {
            if owner(&t).map_err(Refusal::Stop)?.is_none() {
                rows.push(t);
            }
        }
    }
    let mut seen: Vec<String> = Vec::new();
    for t in rows {
        if !seen.contains(&t) {
            seen.push(t);
        }
    }
    Ok((seen, warn))
}

/// How an add's takes were refused: `Die` as `die` said it (exit 1), `Stop` a queue that could not
/// be read (the wrapper's store_rc stops the command).
#[derive(Debug, PartialEq)]
pub enum Refusal {
    Die(String),
    Stop(String),
}

/// item_takes: each row the item `takes:` besides its own `row:`, in the order written.
pub fn item_takes(f: &str) -> Vec<String> {
    let own = hold::item_row(f);
    hold::head(f, "takes")
        .split_whitespace()
        .filter(|t| *t != own)
        .map(String::from)
        .collect()
}

/// The `notes ptask` command a row write runs, as its warning prints it: an empty flag leaves its
/// space, as `${flag[*]}` did.
fn ptask_line(prof: &str, board: &str, agent: bool, verb: &str, id: &str) -> String {
    let p = if prof.is_empty() {
        String::new()
    } else {
        format!("--profile {prof} ")
    };
    let f = if agent { "--owner agent" } else { "" };
    format!("notes {p}ptask {board} {f} {verb} {id}")
}

/// One `notes ptask <board> [--owner agent] <verb> <id>`; whether it went through.
fn ptask(n: &dyn Notes, prof: &str, board: &str, agent: bool, verb: &str, id: &str) -> bool {
    let mut args = vec!["ptask", board];
    if agent {
        args.extend(["--owner", "agent"]);
    }
    args.extend([verb, id]);
    story::call(n, prof, &args).0 == 0
}

/// takes_do: each taken row `<board>:<id>` gets `notes ptask <verb> <id>` on its own sheet and owner
/// (the human sheet for a human row: no --owner agent), found in one `notes board --json` read. A row no
/// longer open is skipped, and one a write cannot reach warns: the item is the state. The warnings.
pub fn takes_do(n: &dyn Notes, verb: &str, rows: &[String]) -> Vec<String> {
    let mut warn = Vec::new();
    if rows.is_empty() || !n.present() {
        return warn;
    }
    let (rc, out) = story::call(n, "", &["board", "--json"]);
    if rc != 0 {
        warn.push(format!(
            "agent-queue: taken rows not marked {verb}: notes board --json failed"
        ));
        return warn;
    }
    let feed = json::parse(&out).unwrap_or(Value::Null);
    for t in rows {
        let (board, id) = t.split_once(':').unwrap_or((t, t));
        let Some(row) = feed.at("rows").items().iter().find(|r| {
            r.at("project").as_str() == Some(board)
                && r.at("id").as_str() == Some(id)
                && matches!(r.at("state").as_str(), Some("open" | "doing"))
        }) else {
            continue;
        };
        let prof = row.at("profile").as_str().unwrap_or("");
        let agent = row.at("owner").as_str().unwrap_or("agent") == "agent";
        if !ptask(n, prof, board, agent, verb, id) {
            warn.push(format!(
                "agent-queue: taken row {id} on {board} not marked {verb}: {}",
                ptask_line(prof, board, agent, verb, id)
            ));
        }
    }
    warn
}

/// mark_takes: mark_row's verb on each row the item takes. The warnings.
pub fn mark_takes(n: &dyn Notes, f: &str, verb: &str) -> Vec<String> {
    takes_do(n, verb, &item_takes(f))
}

/// mark_row: the item's board row records its queue state through notes, the rows' one writer: `run`
/// adds run:MMDD (the sweep puts the row in Now), `start` takes it off again (Next up). Each row the
/// item takes is marked the same way first. A row the write cannot reach warns and the move stands.
pub fn mark_row(n: &dyn Notes, f: &str, verb: &str) -> Vec<String> {
    let mut warn = mark_takes(n, f, verb);
    let row = hold::item_row(f);
    if row.is_empty() || !n.present() {
        return warn;
    }
    let prof = hold::head(f, "profile");
    let agent = matches!(hold::head(f, "owner").as_str(), "" | "agent");
    let (board, id) = row.split_once(':').unwrap_or((&row, &row));
    if !ptask(n, &prof, board, agent, verb, id) {
        warn.push(format!(
            "agent-queue: board row {id} on {board} not marked {verb}: {}",
            ptask_line(&prof, board, agent, verb, id)
        ));
    }
    warn
}

/// The tags a row keeps in shape_sig: the ones a shaper writes that change how dispatch judges the
/// row (fleet-dispatch policy.md), so a shaping fix that is only such a tag reads as a reshape
/// (ar-10107). Gate tags (`#after/`, `#at/`, `#ask/`, `#hold/`) stay out: fleet code adds and clears
/// them while an item runs, and a shaper that gates a row returns it with `--gate`, which checks the gate
/// is pending and skips this check (ar-10257 asked to keep them; that would be a second, unchecked path).
const SHAPE_TAGS: [&str; 3] = ["size/", "needs/", "tier/"];

/// The text of a row with its tags dropped but SHAPE_TAGS: each tag at the start, or one whitespace
/// char and the tag after it, is cut, then runs of whitespace go to one space and the ends are trimmed.
fn shape_words(text: &str) -> String {
    // The end of the tag whose `#` is at `at`, when one is there.
    let tag_end = |at: usize| -> Option<usize> {
        let r = text.get(at..)?.strip_prefix('#')?;
        if SHAPE_TAGS.iter().any(|t| r.starts_with(t)) {
            return None;
        }
        let end = r.find(char::is_whitespace).unwrap_or(r.len());
        (end > 0).then_some(at + 1 + end)
    };
    let mut cut = String::new();
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let hit = if i == 0 { tag_end(0) } else { None }.or_else(|| {
            c.is_whitespace()
                .then(|| tag_end(i + c.len_utf8()))
                .flatten()
        });
        match hit {
            Some(e) => i = e,
            None => {
                cut.push(c);
                i += c.len_utf8();
            }
        }
    }
    cut.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What shape_sig hashes of a feed row: its shaped text, then each detail line but `item: ` links, a
/// line each, trailing newlines cut as `$(...)` cut them. None for a row jq would have failed on.
pub fn shape_text(row: &Value) -> Option<String> {
    let text = match row.at("text") {
        Value::Null | Value::Bool(false) => "",
        v => v.as_str()?,
    };
    let mut lines = vec![shape_words(text)];
    let details = match row.at("details") {
        Value::Null | Value::Bool(false) => &[][..],
        v @ Value::Arr(_) => v.items(),
        _ => return None,
    };
    for d in details {
        let d = d.as_str()?;
        if !d.starts_with("item: ") {
            lines.push(d.to_string());
        }
    }
    Some(lines.join("\n").trim_end_matches('\n').to_string())
}

/// shape_sig: the first 12 hex digits of the SHA-1 of how the open row `project`:`key` reads for
/// shaping. None when notes does not find it open.
pub fn shape_sig(n: &dyn Notes, project: &str, key: &str) -> Option<String> {
    let feed = story::board_feed(n, key)?;
    let row = story::feed_row(&feed, project, key)?;
    let text = shape_text(&row)?;
    Some(fleet_base::sha1::hex(text.as_bytes())[..12].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::Fake;
    use fleet_base::test_util::Scratch;

    const FEED: &str = r#"{"rows":[
        {"project":"ar","id":"ar-1","state":"open","owner":"agent"},
        {"project":"ar","id":"ar-2","state":"doing","profile":"work","owner":"human"},
        {"project":"lab","id":"ar-3","state":"open"},
        {"project":"ar","id":"ar-3","state":"open"},
        {"project":"ar","id":"ar-4","state":"done"}]}"#;

    #[test]
    fn slugify_keeps_the_first_line_as_a_cut_slug() {
        assert_eq!(
            slugify("  Fix: the Hub's core!!\nmore", 40),
            "fix-the-hub-s-core"
        );
        assert_eq!(slugify("--a--", 40), "a");
        assert_eq!(slugify("caf\u{e9} x", 40), "caf-x");
        // the cut lands on a dash, which goes too
        assert_eq!(slugify("abc def", 4), "abc");
        let long =
            "Validate: fix hub core: an ask read back from the hub after a restart keeps its state";
        assert_eq!(
            slugify(long, 40),
            "validate-fix-hub-core-an-ask-read-back-f"
        );
        // an explicit --slug is cut only at SLUG_MAX: a computed name comes back whole
        let name = "validate-fix-hub-core-an-ask-read-back-from-the-h-cdd2fc80";
        assert_eq!(slugify(name, 200), name);
    }

    #[test]
    fn word_list_splits_on_commas_and_space_and_keeps_each_once() {
        assert_eq!(word_list(" a,b  a\nc,"), ["a", "b", "c"]);
    }

    #[test]
    fn row_words_are_board_colon_id_or_a_bare_code_dash_n() {
        for ok in ["ar-1", "agent-runtime:ar-12", "x_y:ab1-0"] {
            assert!(row_word(ok), "{ok}");
        }
        for bad in ["ar", "ar-", "-1", ":ar-1", "ar-1x", "a:b:ar-1", "ar-1-2"] {
            assert!(!row_word(bad), "{bad}");
        }
    }

    #[test]
    fn resolve_finds_the_one_open_row_and_refuses_the_rest() {
        let n = Fake::new(&[("board --json", 0, FEED)]);
        let r = takes_resolve(&n, "AR-1, ar-2 lab:ar-3", false);
        assert_eq!(r.rows, ["ar:ar-1", "ar:ar-2", "lab:ar-3"]);
        assert_eq!(r.err, None);
        // ar-3 is open on two boards: no one row
        let r = takes_resolve(&n, "ar-1 ar-3 ar-2", false);
        assert_eq!(r.rows, ["ar:ar-1"]);
        assert_eq!(
            r.err.as_deref(),
            Some("takes ar-3: not one open row on any board")
        );
        let r = takes_resolve(&n, "ar:ar-4", false);
        assert_eq!(
            r.err.as_deref(),
            Some("takes ar:ar-4: not one open row on any board (on ar)")
        );
        let r = takes_resolve(&n, "ar-1 Bad", false);
        assert_eq!(
            r.err.as_deref(),
            Some("takes names rows as <board>:<id> or <code>-<N>, not bad")
        );
        // lenient: a started row and an unknown one are left out, not refused
        let r = takes_resolve(&n, "ar-2 ar-1 ar-9", true);
        assert_eq!(
            r,
            Resolved {
                rows: vec!["ar:ar-1".into()],
                err: None
            }
        );
        // a row held in Waiting is a phase's to take, and no row an explicit --takes can name
        let held = r#"{"rows":[],"waiting":[{"id":"ar-7","state":"open","project":"ar"}]}"#;
        let n = Fake::new(&[
            ("board --json --waiting", 0, held),
            ("board --json", 0, FEED),
        ]);
        assert_eq!(takes_resolve(&n, "ar-7", true).rows, ["ar:ar-7"]);
        assert!(takes_resolve(&n, "ar-7", false).err.is_some());
        // NEGATIVE CONTROL: a row a phase on the board runs on is no other phase's to close
        let held = held.replace(
            r#""project":"ar"}"#,
            r#""project":"ar","details":["taken by a plan phase, which runs on this row:"]}"#,
        );
        let n = Fake::new(&[("board --json --waiting", 0, held.as_str())]);
        assert_eq!(takes_resolve(&n, "ar-7", true).rows, [""; 0]);
        // NEGATIVE CONTROL: a failed board read knows no row
        let n = Fake::new(&[("board --json", 1, "")]);
        assert_eq!(
            takes_resolve(&n, "ar-1", true).err.as_deref(),
            Some("--takes: notes board --json failed, so no row is known")
        );
    }

    #[test]
    fn add_takes_refuses_an_owned_explicit_row_and_drops_an_owned_phase_row() {
        let n = Fake::new(&[("board --json", 0, FEED)]);
        let owner = |r: &str| Ok((r == "ar:ar-2").then(|| "other".to_string()));
        assert_eq!(
            add_takes(&n, &owner, "ar-1 ar-2", ""),
            Err(Refusal::Die(
                "--takes ar-2: other already works that row; to take it over: agent-queue claim other"
                    .into()
            ))
        );
        let (rows, warn) = add_takes(&n, &owner, "ar-1", "ar-1 ar:ar-2 lab:ar-3 bad").unwrap();
        assert_eq!(rows, ["ar:ar-1", "lab:ar-3"]);
        assert_eq!(
            warn,
            ["agent-queue: takes names rows as <board>:<id> or <code>-<N>, not bad"]
        );
        // A queue that cannot be read stops the add.
        let stop = |_: &str| Err("no queue".to_string());
        assert_eq!(
            add_takes(&n, &stop, "ar-1", ""),
            Err(Refusal::Stop("no queue".into()))
        );
        assert_eq!(add_takes(&n, &owner, "", ""), Ok((vec![], vec![])));
    }

    #[test]
    fn mark_row_marks_the_taken_rows_then_its_own_and_warns_on_a_miss() {
        let s = Scratch::new("takes-mark-row");
        let f = s.0.join("i.md");
        crate::queue::fixture::item_file(
            &f,
            "i",
            "row: ar:ar-7\ntakes: ar:ar-7 ar:ar-1 ar:ar-2 ar:ar-4\nprofile: home\n",
            "t\n",
        );
        let f = f.to_str().unwrap();
        assert_eq!(item_takes(f), ["ar:ar-1", "ar:ar-2", "ar:ar-4"]);
        let n = Fake::new(&[("board --json", 0, FEED), ("ptask ar  run ar-2", 1, "")]);
        let warn = mark_row(&n, f, "run");
        assert_eq!(
            *n.calls.borrow(),
            [
                "|board --json",
                "|ptask ar --owner agent run ar-1",
                "work|ptask ar run ar-2",
                "home|ptask ar --owner agent run ar-7",
            ]
        );
        assert!(warn.is_empty(), "{warn:?}");
        let n = Fake::new(&[
            ("board --json", 0, FEED),
            ("work|ptask", 1, ""),
            ("ar-7", 1, ""),
        ]);
        assert_eq!(
            mark_row(&n, f, "start"),
            [
                "agent-queue: taken row ar-2 on ar not marked start: notes --profile work ptask ar  start ar-2",
                "agent-queue: board row ar-7 on ar not marked start: notes --profile home ptask ar --owner agent start ar-7",
            ]
        );
        // NEGATIVE CONTROL: a failed feed warns once and the item's own row is still marked
        let n = Fake::new(&[("board --json", 1, "")]);
        assert_eq!(
            mark_row(&n, f, "run"),
            ["agent-queue: taken rows not marked run: notes board --json failed"]
        );
        assert!(n.saw("home|ptask ar --owner agent run ar-7"));
    }

    #[test]
    fn shape_words_drop_tags_but_shape_tags_and_squeeze_space() {
        assert_eq!(
            shape_words("#a fix  the #b hub #size/m #c"),
            "fix the hub #size/m"
        );
        assert_eq!(shape_words("  x\t#t\ty  "), "x y");
        assert_eq!(shape_words("a#b c # d"), "a#b c # d");
        assert_eq!(shape_words(""), "");
        assert_eq!(
            shape_words("#a fix #needs/cluster #tier/2 #after/ar-9 #at/2026-12-20/0900 #hold/gpu #ask/abc #why/x"),
            "fix #needs/cluster #tier/2"
        );
        // NEGATIVE CONTROL: a tag that only starts like a kept one is dropped
        assert_eq!(shape_words("fix #sizes/x #needsmore #tiering"), "fix");
    }

    #[test]
    fn shape_sig_changes_when_shaping_only_adds_a_needs_tag() {
        // pmp-508: tagging #needs/cluster was the whole shaping fix, and return refused it as unchanged.
        let feed = |text: &str| {
            format!(r#"{{"rows":[{{"project":"ar","id":"ar-1","state":"open","text":"{text}"}}]}}"#)
        };
        let sig = |text: &str| {
            let f = feed(text);
            shape_sig(
                &Fake::new(&[("board --json --id ar-1", 0, f.as_str())]),
                "ar",
                "ar-1",
            )
        };
        let was = sig("Fix the hub #size/s #why/x");
        assert!(was.is_some());
        assert_ne!(sig("Fix the hub #size/s #why/x #needs/cluster"), was);
        assert_ne!(sig("Fix the hub #size/s #why/x #tier/2"), was);
        // NEGATIVE CONTROL: a gate tag fleet code moves, or one dispatch does not judge by, leaves it
        for gate in [
            "#after/ar-9",
            "#at/2026-12-20/0900",
            "#hold/gpu",
            "#ask/abc",
        ] {
            assert_eq!(
                sig(&format!("Fix the hub #size/s #why/x {gate}")),
                was,
                "{gate}"
            );
        }
        assert_eq!(sig("Fix the hub #size/s #why/x #area/hub"), was);
    }

    #[test]
    fn shape_sig_hashes_the_row_as_sha1sum_did() {
        let feed = r#"{"rows":[{"project":"ar","id":"ar-1","state":"open",
            "text":"Fix the hub #area/x #size/s","details":["why: it broke","item: q-1",""]}]}"#;
        let n = Fake::new(&[("board --json --id ar-1", 0, feed)]);
        let want = fleet_base::sha1::hex(b"Fix the hub #size/s\nwhy: it broke")[..12].to_string();
        assert_eq!(shape_sig(&n, "ar", "ar-1"), Some(want));
        assert_eq!(shape_sig(&n, "lab", "ar-1"), None);
        let n = Fake::new(&[("board --json", 1, feed)]);
        assert_eq!(shape_sig(&n, "ar", "ar-1"), None);
    }
}
