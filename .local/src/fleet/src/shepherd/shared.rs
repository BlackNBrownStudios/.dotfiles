//! shared_sample: one owner for each test red on several branches at once (the state document's
//! `shared`). One test red on many branches is a shared cause, not any one branch's work, so an
//! item of its project that names it owns it, else main's quarantine row, else (ar-5285) an owner
//! of its class, whose record gets the evidence (fold), else a new item filed for it. `.shared`
//! keeps `<fact>\t<owner>` per live episode: an item slug, `row:<board row>` for a quarantine row,
//! or `board:<project>:<id>` for a row filed board-only.
//!
//! One owner per test class: on 2026-11-24 DodgeballCourtPlayTests had an item per red method
//! (ucp-3390, ucp-3391), and ShapeCityTiersPlayTests one beside its class's fix item (ucp-3180 by
//! ucp-3170). A test no item names as Class.Method goes to an owner of its class: the owner a
//! sibling method's episode holds, else a live fix item that is not low and whose title names the
//! class, else an open fix row on the board that names it and no live item works. An item that only
//! cites the class in its brief, or is no fix, owns nothing.

use super::ledger::note;
use super::rows::{s, tostring, tsv};
use super::sys::{self, cmd, now};
use super::Ctx;
use crate::queue;
use crate::text::ident;
use fleet_base::json::{values, Value};
use std::path::PathBuf;

/// Whether `name` stands in `text` as a word: no word character or dot before it, no word
/// character after it.
fn word_in(text: &str, name: &str) -> bool {
    let (t, n) = (text.as_bytes(), name.as_bytes());
    (0..=t.len().saturating_sub(n.len())).any(|i| {
        t.len() >= n.len()
            && t[i..].starts_with(n)
            && (i == 0 || !(ident(t[i - 1]) || t[i - 1] == b'.'))
            && t.get(i + n.len()).is_none_or(|&b| !ident(b))
    })
}

/// Whether a title names a script or config file: the fix is to tooling, not the cause of a red.
fn tooling(title: &str) -> bool {
    let t = title.as_bytes();
    (1..t.len()).any(|i| {
        t[i] == b'.'
            && (ident(t[i - 1]) || t[i - 1] == b'-')
            && ["sh", "py", "yaml", "yml", "ps1"].iter().any(|ext| {
                t[i + 1..].starts_with(ext.as_bytes())
                    && t.get(i + 1 + ext.len()).is_none_or(|&b| !ident(b))
            })
    })
}

/// The test without its parameters.
fn bare(test: &str) -> &str {
    test.split('(').next().unwrap_or("")
}

/// The class a test method is in, parameters off; empty unless the name is Namespace.Class.Method,
/// so a class or namespace that failed whole is not read as one.
fn class(test: &str) -> &str {
    let t = bare(test);
    let p: Vec<&str> = t.split('.').collect();
    if p.len() < 3 {
        return "";
    }
    p[p.len() - 2]
}

/// `Class.Method`, the name an item's slug and title carry.
fn class_method(test: &str) -> String {
    let p: Vec<&str> = bare(test).split('.').collect();
    p[p.len().saturating_sub(2)..].join(".")
}

/// An owner as a reader names it.
fn owner_name(o: &str) -> String {
    if let Some(r) = o.strip_prefix("row:") {
        format!("board row {r} (quarantined on main)")
    } else if let Some(r) = o.strip_prefix("board:") {
        let (p, id) = r.split_once(':').unwrap_or((r, r));
        format!("board row {id} on {p}")
    } else {
        format!("queue item {o}")
    }
}

/// A cell of the document's `shared` rows as `@tsv` wrote it.
fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        v => tsv(&tostring(v)),
    }
}

/// The owner `.shared` holds for a fact: its last line's.
fn owner_of(items: &str, fact: &str) -> Option<String> {
    items
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(f, _)| *f == fact)
        .map(|(_, o)| o.split('\t').next().unwrap_or("").to_string())
        .next_back()
}

/// Main's quarantine entries that have not ended. A lane whose last read failed is skipped: its
/// entries may have left main since.
fn quarantine(path: &std::path::Path) -> Vec<Value> {
    let Some(q) = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| fleet_base::json::parse(&t))
    else {
        return vec![];
    };
    let today = fleet_base::clock::local_day(now());
    let repos: Vec<&Value> = match q.at("repos") {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(o) => o.iter().map(|(_, v)| v).collect(),
        _ => vec![],
    };
    repos
        .into_iter()
        .filter(|r| matches!(r.at("error"), Value::Null))
        .flat_map(|r| r.at("report").at("tests").items())
        .filter(|t| t.at("ends").as_str().unwrap_or("") >= today.as_str())
        .cloned()
        .collect()
}

struct Shared<'a> {
    ctx: &'a Ctx,
    /// The active queue items, `agent-queue list --json --state active`.
    active: Vec<Value>,
    board: Option<Value>,
    board_read: bool,
    quarantine: Vec<Value>,
    /// The document's live episodes, `[fact, test, reason]`.
    rows: Vec<[String; 3]>,
    items: PathBuf,
}

impl Shared<'_> {
    fn proj(&self) -> &str {
        &self.ctx.shared_project
    }

    /// What owns a test: the items that name it, then the quarantine rows that hold it.
    fn owners(&self, test: &str) -> Vec<String> {
        let t = bare(test);
        if t.is_empty() {
            return vec![];
        }
        let p: Vec<&str> = t.split('.').collect();
        let cm = class_method(t);
        let mut qrows: Vec<String> = self
            .quarantine
            .iter()
            .filter(|q| q.at("test").as_str().is_some_and(|x| x == test || x == t))
            .filter_map(|q| {
                q.at("row")
                    .as_str()
                    .filter(|r| !r.is_empty())
                    .map(String::from)
            })
            .collect();
        let mut out: Vec<String> = self
            .active
            .iter()
            .filter(|i| s(i.at("project")) == self.proj() && s(i.at("priority")) != "low")
            .filter(|i| {
                let text = format!("{} {}", s(i.at("task")), s(i.at("title")));
                let cause = !tooling(s(i.at("title")));
                let named = cause && (word_in(&text, t) || word_in(&text, &cm));
                let nightly = cause
                    && s(i.at("slug")).starts_with("nightly-fix-")
                    && p.len() > 1
                    && word_in(&text, p[p.len() - 1])
                    && word_in(&text, p[p.len() - 2]);
                let row = s(i.at("row"));
                let row_id = row.split_once(':').map_or(row, |(_, id)| id);
                let quarantined = s(i.at("type")) == "fix" && qrows.iter().any(|r| r == row_id);
                named || nightly || quarantined
            })
            .map(|i| s(i.at("slug")).to_string())
            .collect();
        qrows.sort();
        qrows.dedup();
        out.extend(qrows.into_iter().map(|r| format!("row:{r}")));
        out
    }

    /// The live fix items that own a red in that class.
    fn class_owners(&self, c: &str) -> Vec<String> {
        if c.is_empty() {
            return vec![];
        }
        self.active
            .iter()
            .filter(|i| {
                s(i.at("project")) == self.proj()
                    && s(i.at("priority")) != "low"
                    && s(i.at("type")) == "fix"
            })
            .filter(|i| word_in(s(i.at("title")), c) && !tooling(s(i.at("title"))))
            .map(|i| s(i.at("slug")).to_string())
            .collect()
    }

    /// The owners on record for the other live episodes of that class, `(owner, test)`; a
    /// quarantine row owns only its own test.
    fn sibling_owners(&self, c: &str, fact: &str) -> Vec<(String, String)> {
        if c.is_empty() {
            return vec![];
        }
        let items = sys::slurp(&self.items);
        self.rows
            .iter()
            .filter(|[f, t, _]| !f.is_empty() && f != fact && class(t) == c)
            .filter_map(|[f, t, _]| {
                let o = owner_of(&items, f).unwrap_or_default();
                (!o.is_empty() && !o.starts_with("row:")).then(|| (o, t.clone()))
            })
            .collect()
    }

    /// Whether that owner holds the test through its class: a live item of the class, or one that
    /// still owns a sibling episode outright.
    fn class_owned(&self, owner: &str, test: &str, fact: &str) -> bool {
        let c = class(test);
        !c.is_empty()
            && (self.class_owners(c).iter().any(|o| o == owner)
                || self
                    .sibling_owners(c, fact)
                    .iter()
                    .any(|(o, t)| o == owner && self.owners(t).iter().any(|x| x == owner)))
    }

    /// The one owner a red in that class goes to, or none.
    fn class_owner(&self, c: &str) -> Option<String> {
        if c.is_empty() {
            return None;
        }
        if let Some((o, _)) = self.sibling_owners(c, "").into_iter().next() {
            return Some(o);
        }
        if let Some(o) = self.class_owners(c).into_iter().next() {
            return Some(o);
        }
        let worked: Vec<&str> = self
            .active
            .iter()
            .filter_map(|i| i.at("row").as_str())
            .collect();
        self.board
            .as_ref()?
            .at("rows")
            .items()
            .iter()
            .find_map(|r| {
                let (p, id) = (r.at("project").as_str()?, r.at("id").as_str()?);
                let key = format!("{p}:{id}");
                let text = s(r.at("text"));
                (p == self.proj()
                    && s(r.at("owner")) == "agent"
                    && s(r.at("type")) == "fix"
                    && s(r.at("priority")) != "low"
                    && !worked.contains(&key.as_str())
                    && word_in(text, c)
                    && !tooling(text))
                .then(|| format!("board:{key}"))
            })
    }

    /// The board from `notes board --json`, read once a sample unless `again` (a row filed since
    /// the read); a board that cannot be read leaves it as it was.
    fn board_read(&mut self, again: bool) {
        if !again && self.board_read {
            return;
        }
        self.board_read = true;
        let out = sys::run(cmd(&["notes", "board", "--json"]));
        if out.rc == 0 && !out.out.is_empty() {
            if let Some(b) = fleet_base::json::parse(&out.out) {
                self.board = Some(b);
            }
        }
    }

    /// The notes profile an open row of the board is on.
    fn row_profile(&self, row: &str) -> Option<String> {
        let (p, k) = row.split_once(':').unwrap_or((row, row));
        self.board
            .as_ref()?
            .at("rows")
            .items()
            .iter()
            .find(|r| r.at("project").as_str() == Some(p) && r.at("id").as_str() == Some(k))
            .and_then(|r| {
                r.at("profile")
                    .as_str()
                    .filter(|x| !x.is_empty())
                    .map(String::from)
            })
    }

    fn item(&self, slug: &str) -> Option<Value> {
        self.active
            .iter()
            .find(|i| i.at("slug").as_str() == Some(slug))
            .cloned()
    }

    /// The active item `slug`, the queue read again when it is not there: an item filed this
    /// sample is not in the read before its add.
    fn fresh_item(&mut self, slug: &str) -> Option<Value> {
        if let Some(i) = self.item(slug) {
            return Some(i);
        }
        let a = sys::tool(queue::TOOL.call(&["list", "--json", "--state", "active"]));
        if a.rc == 0 && !a.out.is_empty() {
            self.active = values(&a.out);
        }
        self.item(slug)
    }

    /// Add `line` as a detail of the open board row `row`, on the profile it is on.
    fn append_detail(&mut self, row: &str, line: &str) -> Result<(), String> {
        let (p, id) = row.split_once(':').unwrap_or((row, row));
        let mut prof = self.row_profile(row);
        if prof.is_none() {
            self.board_read(true);
            prof = self.row_profile(row);
        }
        let prof = prof.ok_or_else(|| format!("row {id} is not open on the board"))?;
        let r = sys::run_both(cmd(&[
            "notes",
            "--profile",
            &prof,
            "ptask",
            p,
            "--owner",
            "agent",
            "edit",
            id,
            "--detail",
            line,
        ]));
        if r.rc == 0 {
            Ok(())
        } else {
            Err(r.out)
        }
    }

    /// Append a red's evidence to the owner of its class. A queued item is edited (`agent-queue edit`), so its
    /// session is briefed with it and its row says it too; a started item or a board-only row gets
    /// it as a detail line on its row, the record. Logged either way.
    fn fold(&mut self, o: &str, c: &str, reason: &str) {
        let ctx = self.ctx;
        let line = format!(
            "Also red on several branches at once, {}: {reason}. fleet-shepherd appended it here, as one owner per test class (ar-5285).",
            fleet_base::clock::local_day(now())
        );
        let folded = |on: &str| {
            note(
                ctx,
                &format!(
                    "shared red: {reason}; appended to {}{on}, which owns a red in {c}",
                    owner_name(o)
                ),
            )
        };
        let mut out = String::new();
        let (row, item) = if let Some(r) = o.strip_prefix("board:") {
            (r.to_string(), false)
        } else {
            let it = self.fresh_item(o);
            let item = it.is_some();
            let it = it.unwrap_or(Value::Null);
            if s(it.at("state")) == "queued" {
                match edit(o, &it, &line) {
                    Ok(()) => return folded(""),
                    Err(e) => out = e,
                }
            }
            (s(it.at("row")).to_string(), item)
        };
        if !row.is_empty() {
            match self.append_detail(&row, &line) {
                Ok(()) => {
                    let id = row.split_once(':').map_or(row.as_str(), |(_, id)| id);
                    return folded(&if item {
                        format!(" on its row {id}")
                    } else {
                        String::new()
                    });
                }
                Err(e) => out = e,
            }
        }
        if out.is_empty() {
            out = "it has no board row".into();
        }
        note(ctx, &format!("shared red: {reason}; owned by {} for its class {c}, but the evidence could not be appended: {out}", owner_name(o)));
    }

    /// Give an unowned red its owner: an item that names the test, else the owner of its class
    /// (the evidence folded into it), else one filed for it.
    fn own(&mut self, fact: &str, test: &str, reason: &str) {
        let ctx = self.ctx;
        let owner = match self.owners(test).into_iter().next() {
            Some(o) => Ok(o),
            None => {
                let cls = class(test);
                if !cls.is_empty() {
                    self.board_read(false);
                }
                if let Some(o) = self.class_owner(cls) {
                    self.fold(&o, cls, reason);
                    self.add_owner(fact, &o);
                    return;
                }
                self.file(test, reason)
            }
        };
        match owner {
            Ok(o) => {
                self.add_owner(fact, &o);
                note(
                    ctx,
                    &format!("shared red: {reason}; owned by {}", owner_name(&o)),
                );
            }
            Err(why) => note(
                ctx,
                &format!("shared red: could not file an owner for {test}: {why}"),
            ),
        }
    }

    /// What a filed board row is now: the item dispatch made of the row, else the row while it is
    /// open, else nothing (closed or dropped). A board that could not be read keeps the row.
    fn board_owner(&self, slug: &str) -> Option<String> {
        let r = slug.strip_prefix("board:").unwrap_or(slug);
        if let Some(i) = self.active.iter().find(|i| i.at("row").as_str() == Some(r)) {
            let it = s(i.at("slug"));
            if !it.is_empty() {
                return Some(it.to_string());
            }
        }
        let Some(board) = &self.board else {
            return Some(slug.to_string());
        };
        let (p, k) = r.split_once(':').unwrap_or((r, r));
        board
            .at("rows")
            .items()
            .iter()
            .any(|x| x.at("project").as_str() == Some(p) && x.at("id").as_str() == Some(k))
            .then(|| slug.to_string())
    }

    /// `fact` mapped to its owner, in the items file.
    fn add_owner(&self, fact: &str, owner: &str) {
        sys::report_write(
            &self.items,
            sys::append(&self.items, format!("{fact}\t{owner}\n")),
        );
    }

    /// Keep the mappings of the document's live facts whose owner still owns the test.
    fn keep(&self) {
        let ctx = self.ctx;
        let Some(items) = crate::store::read_or_set_aside(&self.items) else {
            return;
        };
        let mut keep = String::new();
        for [fact, test, _] in &self.rows {
            let Some(slug) = owner_of(&items, fact).filter(|o| !fact.is_empty() && !o.is_empty())
            else {
                continue;
            };
            let now = if slug.starts_with("board:") {
                self.board_owner(&slug)
            } else {
                Some(slug.clone())
            };
            match now {
                Some(n) if n == slug && slug.starts_with("board:") => keep.push_str(&format!("{fact}\t{slug}\n")),
                Some(n) if self.owners(test).contains(&n) || self.class_owned(&n, test, fact) => {
                    if n != slug {
                        note(ctx, &format!("shared red: {test} is owned by queue item {n}, started from {}", owner_name(&slug)));
                    }
                    keep.push_str(&format!("{fact}\t{n}\n"));
                }
                _ => note(ctx, &format!("shared red: {test} is no longer owned by {}: it landed, is low, does not name the test, or its quarantine ended", owner_name(&slug))),
            }
        }
        sys::report_write(&self.items, sys::replace(&self.items, &keep));
    }

    /// File an owner for a test no record owns: an item of its project.
    fn file(&self, test: &str, reason: &str) -> Result<String, String> {
        let cm = class_method(test);
        let r = sys::tool_both(queue::TOOL.call(&[
            "add",
            "--priority",
            "high",
            "--from",
            "shepherd",
            "--project",
            self.proj(),
            "--tags",
            "#size/s",
            "--slug",
            &format!("shared-red-{cm}"),
            "--repeat",
            "--title",
            &format!("fix(test): {cm} red on several branches at once"),
            &format!("{reason}. One test red on several branches at once is a shared cause, not any one branch's work, and every branch gates again into it until it is owned. You own it: reproduce {test} on a clean origin/main first. If it fails there, land a quarantine line for it in config/ci/quarantine.txt (an expiry and this item's board row, docs/operations/ci.md rule 5) through a normal gate, then fix the cause and remove the line. If it passes on main, it is the branches' shared base (a pin, an asset): name it on the agent board and close this item."),
        ]));
        if let Some(slug) = added(&r.out) {
            return Ok(slug);
        }
        // Taken, slugs being cut to 40 characters: another test's item, or this one's at low.
        let taken = r.out.lines().find_map(|l| {
            l.rfind("already in the queue: ")
                .map(|i| l[i + 22..].to_string())
        });
        if let Some(t) = taken.filter(|t| !t.is_empty() && self.owners(test).contains(t)) {
            return Ok(t);
        }
        if r.out.lines().any(|l| l.starts_with("inboxed ")) {
            return Err("its row went to the outbox, not the queue, so no item owns it until inbox-triage files that row".into());
        }
        Err(sys::last_reason(&r.out).to_string())
    }
}

/// Retask a queued item with `line` after its task; its output when refused.
fn edit(slug: &str, it: &Value, line: &str) -> Result<(), String> {
    let r = sys::tool_both(queue::TOOL.call(&[
        "edit",
        slug,
        &format!("{}\n\n{line}", s(it.at("task"))),
    ]));
    if r.rc == 0 {
        Ok(())
    } else {
        Err(r.out)
    }
}

/// The owner an `agent-queue add` printed. A queued add prints `<state> <slug> -> <item file>`; a
/// board-only one (agent-queue overflow_row) `held <slug> -> <board>:<id>`, and that row owns the
/// test until dispatch starts it. An `inboxed <slug> -> inbox` add filed its row to the outbox and
/// queued nothing, so it owns nothing: read as an item, it told every branch to wait on an item
/// that never existed (5h STALLED, 2026-12-01, ar-5878).
fn added(out: &str) -> Option<String> {
    for l in out.lines() {
        if l.starts_with("inboxed ") {
            return None;
        }
        let mut w = l.splitn(3, ' ');
        let (Some(state), Some(slug), Some(rest)) = (w.next(), w.next(), w.next()) else {
            continue;
        };
        let Some(dest) = rest.strip_prefix("-> ") else {
            continue;
        };
        if !state.bytes().all(|b| b.is_ascii_lowercase()) || slug.is_empty() {
            continue;
        }
        let dest = dest.split(' ').next().unwrap_or("");
        if state == "held" && dest.contains(':') {
            return Some(format!("board:{dest}"));
        }
        return Some(slug.to_string());
    }
    None
}

pub fn shared_sample(ctx: &Ctx) -> i32 {
    let items = ctx.ledger.join(".shared");
    if !sys::touch(&items) {
        return 0;
    }
    let a = sys::tool(queue::TOOL.call(&["list", "--json", "--state", "active"]));
    if a.rc != 0 {
        return 0;
    }
    let Some(doc) = std::fs::read_to_string(&ctx.state)
        .ok()
        .and_then(|t| fleet_base::json::parse(&t))
    else {
        return 0;
    };
    let rows = doc
        .at("shared")
        .items()
        .iter()
        .filter(|r| !r.at("escalated").truthy())
        .map(|r| [cell(r.at("fact")), cell(r.at("test")), cell(r.at("reason"))])
        .collect();
    let mut sh = Shared {
        ctx,
        active: values(&a.out),
        board: None,
        board_read: false,
        quarantine: quarantine(&ctx.quarantine),
        rows,
        items: items.clone(),
    };
    // One read of the board (every open row, every profile) a sample, only while a row owns a red.
    if sys::slurp(&items).contains("\tboard:") {
        let b = sys::run(cmd(&["notes", "board", "--json"]));
        if b.rc == 0 {
            sh.board_read = true;
            sh.board = fleet_base::json::parse(&b.out);
        }
    }
    // A queue that reads empty proves no owner gone, so it keeps every mapping and only files for
    // the rest.
    if !a.out.is_empty() {
        sh.keep();
    }
    for [fact, test, reason] in sh.rows.clone() {
        if !fact.is_empty() && owner_of(&sys::slurp(&items), &fact).is_none() {
            sh.own(&fact, &test, &reason);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_stands_alone() {
        assert!(word_in("fix Foo.Bar red", "Foo.Bar"));
        assert!(word_in("Foo.Bar", "Foo.Bar"));
        assert!(
            !word_in("fix NS.Foo.Bar", "Foo.Bar"),
            "a dot before is part of a longer name"
        );
        assert!(!word_in("fix Foo.Barn", "Foo.Bar"));
        assert!(word_in("Foo.Bar(1)", "Foo.Bar"));
        assert!(word_in("xFoo Foo", "Foo"), "a later occurrence counts");
        assert!(!word_in("ab", "abc"));
    }

    #[test]
    fn tooling_names_a_script_or_config() {
        assert!(tooling("fix(ci): run-tests.sh drops output"));
        assert!(tooling("fix pick.py"));
        assert!(tooling("bump ci.yml, then"));
        assert!(tooling("a.yaml"));
        assert!(!tooling("fix Foo.shape test"));
        assert!(!tooling(".sh alone"));
        assert!(!tooling("Foo.Bar red"));
    }

    #[test]
    fn class_needs_namespace_class_method() {
        assert_eq!(class("NS.Cls.Meth(1,2)"), "Cls");
        assert_eq!(class("A.B.Cls.Meth"), "Cls");
        assert_eq!(class("Cls.Meth"), "");
        assert_eq!(class_method("NS.Cls.Meth(1)"), "Cls.Meth");
        assert_eq!(class_method("Meth"), "Meth");
    }

    #[test]
    fn added_reads_the_owner_the_queue_printed() {
        assert_eq!(
            added("queued shared-red-A.B -> /q/x.md"),
            Some("shared-red-A.B".into())
        );
        assert_eq!(
            added("held shared-red-A.B -> ucp:ucp-1 (board)"),
            Some("board:ucp:ucp-1".into())
        );
        assert_eq!(added("inboxed shared-red-A.B -> inbox"), None);
        assert_eq!(added("queued  -> /q/x.md"), None, "no slug names no owner");
        for item in ["held s -> /q/s.md", "queued s -> a:b"] {
            assert_eq!(added(item), Some("s".into()), "an item, not a row: {item}");
        }
        assert_eq!(
            added("agent-queue: shared-red-A.B is already in the queue: shared-red-A.B"),
            None
        );
    }

    #[test]
    fn owner_names_read_for_a_human() {
        assert_eq!(
            owner_name("row:ucp:ucp-9"),
            "board row ucp:ucp-9 (quarantined on main)"
        );
        assert_eq!(owner_name("board:ucp:ucp-9"), "board row ucp-9 on ucp");
        assert_eq!(owner_name("ar-1"), "queue item ar-1");
    }

    #[test]
    fn owners_read_items_then_quarantine_rows() {
        let ctx = crate::shepherd::cli::tests::ctx(std::path::Path::new("/nonexistent"));
        let sh = Shared {
            ctx: &ctx,
            active: values(
                r#"{"slug":"a","project":"unity-core-playground","title":"fix Cls.Meth red"}
                {"slug":"b","project":"unity-core-playground","title":"fix run.sh","task":"Cls.Meth"}
                {"slug":"c","project":"unity-core-playground","priority":"low","title":"Cls.Meth"}
                {"slug":"d","project":"other","title":"Cls.Meth"}
                {"slug":"e","project":"unity-core-playground","type":"fix","row":"ucp:ucp-7"}
                {"slug":"f","project":"unity-core-playground","type":"fix","title":"Cls is flaky"}"#,
            ),
            board: None,
            board_read: false,
            quarantine: values(
                r#"{"test":"NS.Cls.Meth","row":"ucp-7"} {"test":"NS.Cls.Meth(2)","row":"ucp-8"} {"test":"X.Y.Z","row":"ucp-9"}"#,
            ),
            rows: vec![],
            items: PathBuf::from("/nonexistent/.shared"),
        };
        assert_eq!(
            sh.owners("NS.Cls.Meth(2)"),
            ["a", "e", "row:ucp-7", "row:ucp-8"]
        );
        assert_eq!(sh.class_owners("Cls"), ["f"]);
        assert_eq!(sh.class_owner("Cls"), Some("f".into()));
        assert_eq!(sh.class_owner("Other"), None);
    }

    #[test]
    fn the_last_line_for_a_fact_owns_it() {
        assert_eq!(owner_of("f1\ta\nf2\tb\nf1\tc\n", "f1"), Some("c".into()));
        assert_eq!(owner_of("f1\ta\n", "f2"), None);
    }

    /// A `Shared` over those active items and board, in the project the cli test context names.
    fn shared_over<'a>(ctx: &'a Ctx, active: &str, board: Option<&str>) -> Shared<'a> {
        Shared {
            ctx,
            active: values(active),
            board: board.and_then(fleet_base::json::parse),
            board_read: board.is_some(),
            quarantine: vec![],
            rows: vec![],
            items: PathBuf::from("/nonexistent/.shared"),
        }
    }

    const RED: &str = "P.Tests.FooTests.Bar(\"x\")";

    #[test]
    fn an_item_naming_only_the_class_or_low_priority_or_a_longer_method_is_no_owner() {
        let ctx = crate::shepherd::cli::tests::ctx(std::path::Path::new("/nonexistent"));
        for item in [
            r#"{"project":"unity-core-playground","slug":"cls-only","task":"fix FooTests on the nightly"}"#,
            r#"{"project":"unity-core-playground","slug":"gate-spread","priority":"low","task":"the watch lumps FooTests.Bar per-branch reds"}"#,
            r#"{"project":"unity-core-playground","slug":"longer","task":"fix FooTests.BarBaz"}"#,
            r#"{"project":"unity-core-playground","slug":"full-longer","task":"P.Tests.FooTests.BarBaz red"}"#,
        ] {
            let sh = shared_over(&ctx, item, None);
            assert_eq!(sh.owners(RED), Vec::<String>::new(), "{item}");
            assert_eq!(sh.class_owner(class(RED)), None, "no fix item: {item}");
        }
        let named = shared_over(
            &ctx,
            r#"{"project":"unity-core-playground","slug":"exact","task":"fix FooTests.Bar"}"#,
            None,
        );
        assert_eq!(named.owners(RED), ["exact"]);
    }

    #[test]
    fn a_nightly_fix_item_naming_the_class_and_method_apart_owns_the_red() {
        let ctx = crate::shepherd::cli::tests::ctx(std::path::Path::new("/nonexistent"));
        let nightly = |slug: &str, task: &str| {
            shared_over(
                &ctx,
                &format!(
                    r#"{{"project":"unity-core-playground","slug":"{slug}","priority":"urgent","task":"{task}"}}"#
                ),
                None,
            )
            .owners(RED)
        };
        assert_eq!(
            nightly(
                "nightly-fix-foo-ucp-8",
                "fix(test): FooTests, 3 cases red; Bar red solo too"
            ),
            ["nightly-fix-foo-ucp-8"]
        );
        assert!(
            nightly("nightly-fix-baz-ucp-7", "fix(test): BazTests, Bar red solo").is_empty(),
            "the method under another class"
        );
        assert!(
            nightly("other", "FooTests, Bar red solo").is_empty(),
            "an item that is not a nightly-fix names both apart and owns nothing"
        );
    }

    #[test]
    fn an_item_titled_by_a_tool_or_of_another_project_owns_nothing_by_name_or_class() {
        let ctx = crate::shepherd::cli::tests::ctx(std::path::Path::new("/nonexistent"));
        let board = r#"{"rows":[{"project":"unity-core-playground","id":"ucp-5","owner":"agent","type":"fix","priority":"high","text":"fix(ci): run-report.py drops FooTests results"}]}"#;
        let sh = shared_over(
            &ctx,
            r#"{"project":"unity-core-playground","slug":"tool","type":"fix","priority":"high","title":"fix(ci): merge-main.sh exit-4 FooTests run tests nothing","task":"P.Tests.FooTests.Bar red on 3 branches"}
            {"project":"agent-runtime","slug":"ar-1","type":"fix","priority":"high","title":"fix(fleet-shepherd): FooTests owner","task":"P.Tests.FooTests.Bar went to the wrong owner"}"#,
            Some(board),
        );
        assert_eq!(sh.owners(RED), Vec::<String>::new());
        assert_eq!(
            sh.class_owner("FooTests"),
            None,
            "a tool title and a tool board row name a cause of no red"
        );
        let cause = shared_over(
            &ctx,
            r#"{"project":"unity-core-playground","slug":"cause","type":"fix","priority":"high","title":"fix(tests): FooTests exit-4 runs nothing","task":"x"}"#,
            Some(board),
        );
        assert_eq!(cause.class_owner("FooTests"), Some("cause".into()));
        let row = shared_over(
            &ctx,
            "",
            Some(
                r#"{"rows":[{"project":"unity-core-playground","id":"ucp-6","owner":"agent","type":"fix","priority":"high","text":"fix FooTests exit-4"}]}"#,
            ),
        );
        assert_eq!(
            row.class_owner("FooTests"),
            Some("board:unity-core-playground:ucp-6".into())
        );
    }

    #[test]
    fn only_a_quarantine_entry_still_running_on_a_read_lane_counts() {
        let d = fleet_base::test_util::Scratch::new("shared-quarantine");
        let p = d.0.join("q.json");
        assert!(quarantine(&p).is_empty());
        let today = fleet_base::clock::local_day(now());
        std::fs::write(
            &p,
            format!(
                r#"{{"repos":{{"a":{{"report":{{"tests":[{{"test":"today","ends":"{today}"}},{{"test":"past","ends":"2020-01-01"}},{{"test":"none"}}]}}}},
                "b":{{"error":"timeout","report":{{"tests":[{{"test":"unread","ends":"9999-01-01"}}]}}}}}}}}"#
            ),
        )
        .unwrap();
        let held: Vec<String> = quarantine(&p)
            .iter()
            .map(|t| s(t.at("test")).to_string())
            .collect();
        assert_eq!(held, ["today"]);
    }

    #[test]
    fn a_cell_is_its_text_and_empty_for_null() {
        assert_eq!(cell(&Value::Null), "");
        assert_eq!(cell(&fleet_base::json::parse("\"a b\"").unwrap()), "a b");
        assert_eq!(cell(&fleet_base::json::parse("3").unwrap()), "3");
    }

    /// Two live episodes of FooTests, the first with an owner on record.
    fn episodes<'a>(ctx: &'a Ctx, active: &str, owner: &str) -> Shared<'a> {
        std::fs::create_dir_all(&ctx.ledger).unwrap();
        let items = ctx.ledger.join(".shared");
        std::fs::write(&items, format!("f1\t{owner}\n")).unwrap();
        Shared {
            rows: [
                ("f1", "P.Tests.FooTests.Bar"),
                ("f2", "P.Tests.FooTests.Baz"),
            ]
            .map(|(f, t)| [f, t, "why"].map(String::from))
            .to_vec(),
            items,
            ..shared_over(ctx, active, None)
        }
    }

    #[test]
    fn a_class_red_goes_to_its_siblings_owner_but_never_to_a_quarantine_row() {
        let d = fleet_base::test_util::Scratch::new("shared-sibling");
        let ctx = crate::shepherd::cli::tests::ctx(&d.0);
        let sh = episodes(&ctx, "", "ar-1");
        let bar = || ("ar-1".to_string(), "P.Tests.FooTests.Bar".to_string());
        assert_eq!(sh.sibling_owners("FooTests", "f2"), [bar()]);
        assert!(sh.sibling_owners("FooTests", "f1").is_empty(), "itself");
        assert!(sh.sibling_owners("Other", "f2").is_empty());
        assert!(sh.sibling_owners("", "f2").is_empty());
        assert_eq!(sh.class_owner("FooTests"), Some("ar-1".into()));
        let sh = episodes(&ctx, "", "row:ucp-7");
        assert!(sh.sibling_owners("FooTests", "f2").is_empty());
    }

    #[test]
    fn a_class_is_held_by_its_fix_item_or_by_the_owner_of_a_named_sibling() {
        let d = fleet_base::test_util::Scratch::new("shared-held");
        let ctx = crate::shepherd::cli::tests::ctx(&d.0);
        let baz = "P.Tests.FooTests.Baz";
        let named =
            r#"{"project":"unity-core-playground","slug":"ar-1","task":"fix FooTests.Bar"}"#;
        assert!(episodes(&ctx, named, "ar-1").class_owned("ar-1", baz, "f2"));
        assert!(
            !episodes(&ctx, "", "ar-1").class_owned("ar-1", baz, "f2"),
            "it no longer owns the sibling either"
        );
        assert!(!episodes(&ctx, named, "ar-1").class_owned("ar-2", baz, "f2"));
        let fix = r#"{"project":"unity-core-playground","slug":"ar-3","type":"fix","title":"fix FooTests"}"#;
        let sh = episodes(&ctx, fix, "x");
        assert!(sh.class_owned("ar-3", baz, "f2"));
        assert!(
            !sh.class_owned("ar-3", "FooTests.Baz", "f2"),
            "no namespace, no class"
        );
    }

    #[test]
    fn a_mapping_lasts_while_its_owner_still_owns_the_test() {
        let d = fleet_base::test_util::Scratch::new("shared-keep");
        let ctx = crate::shepherd::cli::tests::ctx(&d.0);
        let kept = |active: &str, owner: &str| {
            let sh = episodes(&ctx, active, owner);
            sh.keep();
            sys::slurp(&sh.items)
        };
        let named = r#"{"project":"unity-core-playground","slug":"ar-1","row":"ucp:ucp-5","task":"fix FooTests.Bar"}"#;
        assert_eq!(kept(named, "ar-1"), "f1\tar-1\n");
        assert_eq!(kept("", "ar-1"), "", "its item landed");
        assert_eq!(
            kept("", "board:ucp:ucp-5"),
            "f1\tboard:ucp:ucp-5\n",
            "a board not read keeps its row"
        );
        assert_eq!(
            kept(named, "board:ucp:ucp-5"),
            "f1\tar-1\n",
            "the item started from the row takes it over"
        );
    }

    #[test]
    fn a_filed_row_is_its_item_then_itself_while_open() {
        let ctx = crate::shepherd::cli::tests::ctx(std::path::Path::new("/nonexistent"));
        let board = r#"{"rows":[{"project":"ucp","id":"ucp-5","profile":"home"},{"project":"ucp","id":"ucp-6","profile":""}]}"#;
        let sh = shared_over(&ctx, r#"{"slug":"i","row":"ucp:ucp-5"}"#, Some(board));
        assert_eq!(sh.board_owner("board:ucp:ucp-5"), Some("i".into()));
        assert_eq!(
            sh.board_owner("board:ucp:ucp-6"),
            Some("board:ucp:ucp-6".into())
        );
        assert_eq!(sh.board_owner("board:ucp:ucp-7"), None);
        assert_eq!(sh.board_owner("board:other:ucp-6"), None);
        assert_eq!(sh.row_profile("ucp:ucp-5"), Some("home".into()));
        assert_eq!(sh.row_profile("ucp:ucp-6"), None);
        assert_eq!(sh.row_profile("other:ucp-5"), None);
        assert!(sh.item("i").is_some() && sh.item("j").is_none());
    }

    #[test]
    fn a_class_goes_to_an_open_fix_row_no_live_item_works() {
        let ctx = crate::shepherd::cli::tests::ctx(std::path::Path::new("/nonexistent"));
        let owner = |active: &str, over: &str| {
            let board = format!(
                r#"{{"rows":[{{"project":"unity-core-playground","id":"ucp-6","owner":"agent","type":"fix","priority":"high","text":"fix FooTests"{over}}}]}}"#
            );
            shared_over(&ctx, active, Some(&board)).class_owner("FooTests")
        };
        assert!(owner("", "").is_some());
        for over in [
            r#","owner":"human""#,
            r#","type":"feat""#,
            r#","priority":"low""#,
            r#","project":"other""#,
            r#","text":"fix FooTestsMore""#,
        ] {
            assert_eq!(owner("", over), None, "{over}");
        }
        let worked = r#"{"slug":"i","row":"unity-core-playground:ucp-6"}"#;
        assert_eq!(owner(worked, ""), None);
    }
}
