//! What an item that waits puts on its board row, and the checks an add or a `set` makes first: the
//! gate tags a returned or added item's row takes (`after/<row>`, the hold tags), the refusals for an
//! `after:` or a hold tag that could never release, and the answers the starts ask (does it wait, is
//! dispatch held). The gate verb that reads them back is gate.rs. A refusal is an `Err`, which the
//! op prints as `agent-queue: <why>`.

use super::hold::{has_word, head, item_row, Eval, World};
use super::{asks, board, gate, store, tags};
use std::path::Path;

/// The first active item of that slug.
fn find_item(dir: &Path, slug: &str) -> Option<String> {
    let f = store::active_copies(dir, slug).into_iter().next()?;
    Some(f.display().to_string())
}

fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
}

/// The PRs the item `slug` itself recorded (its `open_pr:` and `pr:`, and any the same `set` writes:
/// `set`). A `pr:` gate on one waits for the item's own work to merge, so it never releases.
pub fn own_prs(dir: &Path, slug: &str, set: &str) -> Vec<String> {
    let mut refs: Vec<String> = words(set).map(String::from).collect();
    if let Some(f) = find_item(dir, slug) {
        refs.extend(words(&head(&f, "open_pr")).map(String::from));
        refs.extend(words(&head(&f, "pr")).map(String::from));
    }
    refs
}

/// check_tags: why the queue could not read a hold tag, so a gate is never silently open or shut.
/// Given the item's `slug` (a `set`), a `pr:` tag on the item's own PR is refused too. A board gate
/// (`board_gate`) may name a decision sheet's line or project.
pub fn check_tags(
    w: &World,
    tags_text: &str,
    slug: Option<&str>,
    set: &str,
    board_gate: bool,
) -> Result<(), String> {
    let (root, bin) = (&w.asks, &w.ask_bin);
    let names = |id: &str| asks::answer_names(bin, root, id);
    let pending = |spec: &str| asks::pending(Some(root), spec, &names);
    let options = |id: &str| asks::options_for(root, id);
    let desk = format!(" {tags_text} ").contains(" desk:");
    let ctx = tags::Ctx {
        slug: slug.map(String::from),
        own_prs: slug.map_or_else(Vec::new, |s| own_prs(&w.dir, s, set)),
        desk_classes: if desk {
            gate::desk_classes(&w.hold_bin)
        } else {
            Vec::new()
        },
        board_gate,
    };
    tags::check(
        tags_text,
        &ctx,
        &tags::Asks {
            pending: &pending,
            options: &options,
        },
    )
}

/// check_after: refuse an `after:` slug no item has, or one naming the item itself, since neither
/// ever releases.
pub fn check_after(dir: &Path, slugs: &str, own: &str) -> Result<(), String> {
    for s in slugs.split_whitespace() {
        if s == own {
            return Err(format!("--after {s}: an item cannot wait on itself"));
        }
        if find_item(dir, s).is_none()
            && !store::done_status(dir, s).is_some_and(|st| !st.is_empty())
        {
            return Err(format!("--after {s}: no item has that slug"));
        }
    }
    Ok(())
}

/// The gates an item's row takes, from the header values of the item.
pub struct Writer<'a> {
    w: &'a World,
    e: Eval<'a>,
    /// AQ_KEEP_AFTER: the failed items a settle-after return keeps.
    pub keep_after: String,
    /// OWN_PR_SET: the PRs the `set` under way writes.
    pub own_pr_set: String,
    /// AQ_ROWS_FILED: the rows `add --plan` just filed.
    pub rows_filed: String,
}

/// An id a hashtag can carry: letters, digits and `_ . / -`.
fn hashtag_id(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-'))
}

/// The date of an `at:YYYY-MM-DDT...` tag.
fn at_day(t: &str) -> bool {
    let b = t.as_bytes();
    t.len() > 13
        && t.is_ascii()
        && t.starts_with("at:")
        && b[7] == b'-'
        && b[10] == b'-'
        && b[13] == b'T'
        && [3, 4, 5, 6, 8, 9, 11, 12]
            .iter()
            .all(|&i| b[i].is_ascii_digit())
}

impl<'a> Writer<'a> {
    pub fn new(w: &'a World) -> Self {
        Writer {
            w,
            e: Eval::new(w),
            keep_after: String::new(),
            own_pr_set: String::new(),
            rows_filed: String::new(),
        }
    }

    fn own_pr(&self, slug: &str, r: &str) -> bool {
        own_prs(&self.w.dir, slug, &self.own_pr_set)
            .iter()
            .any(|x| x.eq_ignore_ascii_case(r))
    }

    /// `after/<row id>` for each live `after:` slug: its item's row.
    fn after_gates(
        &mut self,
        slug: &str,
        after: &str,
        chain: &str,
        verb: &str,
    ) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for s in after.split_whitespace() {
            let ast = self.e.after_status(s);
            // A closed after: is met or settled, except the failed item settle-after keeps: its row runs again.
            let g = if ast.is_empty() {
                find_item(&self.w.dir, s)
            } else if has_word(&self.keep_after, s) {
                store::latest_done(&self.w.dir, s).map(|p| p.display().to_string())
            } else {
                continue;
            };
            let row = g.map(|f| item_row(&f)).unwrap_or_default();
            if row.is_empty() && chain.contains(&format!(" {s} ")) {
                continue;
            }
            if row.is_empty() {
                return Err(no_row(slug, s, verb));
            }
            let id = row.split_once(':').map_or(row.as_str(), |(_, k)| k);
            if !hashtag_id(id) {
                return Err(format!("cannot {verb} {slug}: it waits on {s}, whose row id '{id}' has no board form (a hashtag is letters, digits and _ . / -)"));
            }
            out.push(format!("after/{id}"));
        }
        Ok(out)
    }

    /// The board tag of one hold tag that holds the item now, none when it is not a gate or is clear.
    fn tag_gate(
        &mut self,
        slug: &str,
        t: &str,
        attag: &str,
        chain: &str,
        verb: &str,
    ) -> Result<Option<String>, String> {
        let w = self.w;
        if t.strip_prefix("pr:")
            .is_some_and(|r| !r.is_empty() && self.own_pr(slug, r))
        {
            eprintln!("agent-queue: {slug}: dropped {t} from the gates, it is the item's own PR");
            return Ok(None);
        }
        if let Some(id) = t.strip_prefix("ask:").filter(|i| !i.is_empty()) {
            let names = |i: &str| asks::answer_names(&w.ask_bin, &w.asks, i);
            if asks::pending(Some(&w.asks), id, &names) == "no such ask" {
                eprintln!(
                    "agent-queue: {slug}: dropped {t} from the gates, no agent-ask has that id"
                );
                return Ok(None);
            }
        } else if ["at:", "rbw:", "pr:", "hold:", "nightly:"]
            .iter()
            .any(|p| t.starts_with(p))
        {
            // Judged with the item's at: date, as hold_for judges a nightly: on that night.
            let held = self.e.hold(
                "",
                &format!(
                    "{t}{}",
                    if attag.is_empty() {
                        String::new()
                    } else {
                        format!(" {attag}")
                    }
                ),
                "",
                "",
                false,
            );
            if !held.why.starts_with(t) {
                return Ok(None);
            }
        } else {
            return Ok(None);
        }
        let day = (!attag.is_empty()).then(|| &attag[3..13]);
        tags::board_tag(t, day).map(Some).ok_or_else(|| {
            let fix = if chain.is_empty() { "pass --tags without it".to_string() } else { format!("set {slug} tags= without it first") };
            format!("cannot {verb} {slug}: its hold {t} has no board form (a hashtag is letters, digits and _ . / -); {fix}")
        })
    }

    /// pending_gates: the board gate tags (no #, space-separated) for what an item still waits on, so
    /// its row waits on the board for the same: each live `after:` slug as `after/<its row's id>`, and
    /// each hold tag holding it now. `chain` is the slugs this return closes, space-padded; `verb` is
    /// the act a refusal names (`return`, or `hold` for an add).
    pub fn pending_gates(
        &mut self,
        slug: &str,
        after: &str,
        tags_text: &str,
        chain: &str,
        verb: &str,
    ) -> Result<String, String> {
        let mut out = self.after_gates(slug, after, chain, verb)?;
        let attag = tags_text
            .split_whitespace()
            .rev()
            .find(|t| at_day(t))
            .unwrap_or("");
        let mut desk = String::new();
        for t in tags_text.split_whitespace() {
            if let Some(d) = t.strip_prefix("desk:").filter(|d| !d.is_empty()) {
                desk = format!("desk/{d}");
            } else if let Some(g) = self.tag_gate(slug, t, attag, chain, verb)? {
                out.push(g);
            }
        }
        if !desk.is_empty() && out.iter().any(|g| g.starts_with("hold/")) {
            out.push(desk);
        }
        Ok(out.join(" "))
    }

    /// add_gates: the item slugs of `after`, the words of it that are an open row's id (no item's
    /// slug) whose gate is still pending, and what the add's own `after:` and tags hold it on now.
    pub fn add_gates(
        &mut self,
        slug: &str,
        after: &str,
        tags_text: &str,
        notes: &str,
    ) -> Result<[String; 3], String> {
        let (mut items, mut rows) = (Vec::new(), Vec::new());
        for s in after.split_whitespace() {
            let is_row = s.split_once('-').is_some_and(|(a, n)| {
                !a.is_empty()
                    && a.bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    && !n.is_empty()
                    && n.bytes().all(|b| b.is_ascii_digit())
            });
            if !is_row
                || find_item(&self.w.dir, s).is_some()
                || store::done_status(&self.w.dir, s).is_some_and(|st| !st.is_empty())
            {
                items.push(s);
            } else if has_word(&self.rows_filed, s) {
                rows.push(s);
            } else {
                let l = gate::Gate::new(self.w, notes, false).lines(&[format!("after/{s}")]);
                match l.first() {
                    Some(l) if l.state == "pending" => rows.push(s),
                    Some(l) if l.blocks() => return Err(format!("--after {s}: {}", l.why)),
                    _ => {}
                }
            }
        }
        let items = items.join(" ");
        check_after(&self.w.dir, &items, slug)?;
        let h = self.e.hold(&items, tags_text, "", "", false);
        if h.dead {
            return Err(format!("{slug} would never start: {}", h.why));
        }
        Ok([items, rows.join(" "), h.why])
    }

    /// board_gates: the gate tags of an add filed as its board row: pending_gates for what holds it,
    /// plus `after/<id>` for each row it waits on.
    pub fn board_gates(
        &mut self,
        slug: &str,
        tags_text: &str,
        add_hold: &str,
        items: &str,
        rows: &str,
    ) -> Result<String, String> {
        let mut gates = if add_hold.is_empty() {
            String::new()
        } else {
            self.pending_gates(slug, items, tags_text, "", "hold")?
        };
        for s in rows.split_whitespace() {
            gates += &format!("{}after/{s}", if gates.is_empty() { "" } else { " " });
        }
        Ok(gates)
    }

    /// start_gate: a start by hand waits on what holds the item, as the queue does: a live or dead
    /// `after:` or a tag gate that is not clear refuses it, naming `fix`. `item` is the queued item,
    /// for the stack check; none for an add.
    pub fn start_gate(
        &mut self,
        slug: &str,
        after: &str,
        tags_text: &str,
        verb: &str,
        fix: &str,
        item: &str,
    ) -> Result<(), String> {
        let h = self.e.hold(after, tags_text, "", item, false);
        if h.dead {
            return Err(format!("{slug} cannot {verb}: {}", h.why));
        }
        if !h.why.is_empty() {
            return Err(format!(
                "{slug} waits on {}, so it cannot {verb}: {fix}",
                h.why
            ));
        }
        Ok(())
    }

    /// hold_reason: why a queued item cannot start yet, empty when it can.
    pub fn hold_reason(&mut self, file: &str) -> String {
        self.e
            .hold(&head(file, "after"), &head(file, "tags"), file, "", false)
            .why
    }

    /// dispatch_held: the dispatch hold keeps agent-queue from starting those items itself, asked as
    /// no session; a failing agent-hold holds.
    pub fn dispatch_held(&self, slugs: &str) -> bool {
        let why = self.e.hold_pending("dispatch", "");
        if why.is_empty() {
            return false;
        }
        eprintln!("agent-queue: dispatch is held ({why}), so {slugs} stays queued for the next dispatch pass");
        true
    }
}

fn no_row(slug: &str, s: &str, verb: &str) -> String {
    if verb == "return" {
        format!("cannot return {slug}: it waits on {s}, which has no board row for its row to wait on (#after/<row-id>); return {s}, which takes {slug} back with it, or set {slug} after= without it")
    } else {
        format!("cannot hold {slug} on the board: it waits on {s}, which has no board row for its row to wait on (#after/<row-id>); give {s} a row (agent-queue set {s} row=<board>:<id>), or add {slug} without --after {s}")
    }
}

/// waits_on: the item file's `after:` names that slug.
pub fn waits_on(file: &str, slug: &str) -> bool {
    has_word(&head(file, "after"), slug)
}

/// waits_turn: a normal or low item waits for a dispatch pass, which starts the queue in priority
/// order, so such work never jumps it; urgent and high start at once. Says so when it waits.
pub fn waits_turn(slug: &str, priority: &str) -> Option<String> {
    matches!(priority, "normal" | "low").then(|| {
        format!(
            "agent-queue: {slug} is {priority} priority, so a dispatch pass starts it in its turn"
        )
    })
}

/// gate_row: add those gate tags to the board row through notes (`ptask tag --add`), as unstart_row
/// writes it. The command, for a refusal to name; whether notes took it.
pub fn gate_row(
    notes: &str,
    row: &str,
    profile: &str,
    lane: &str,
    gates: &[&str],
) -> (String, bool) {
    let (board, id) = row.split_once(':').unwrap_or((row, row));
    let agent = matches!(lane, "" | "agent");
    let flag = if agent { "--agent" } else { "" };
    let adds: Vec<&str> = gates.iter().flat_map(|g| ["--add", *g]).collect();
    let prof = if profile.is_empty() {
        String::new()
    } else {
        format!("--profile {profile} ")
    };
    let hint = format!(
        "notes {prof}ptask {board} {flag} tag {} {id}",
        adds.join(" ")
    );
    let mut args: Vec<&str> = Vec::new();
    if !profile.is_empty() {
        args.extend(["--profile", profile]);
    }
    args.extend(["ptask", board]);
    args.extend(agent.then_some("--agent"));
    args.push("tag");
    args.extend(&adds);
    args.push(id);
    (hint, super::hold::run(notes, &args, &[]).0 == 0)
}

/// outbox_filed: triage filed the follow-up line `#from/<slug>` as row `ref`: every open row gated
/// `#outbox/<slug>` takes `#after/<id>` in its place (beside it while another line from the slug
/// still waits), so it starts once the prerequisite's row closes. Prints each row it moved; false
/// when one could not be moved (the gate reads dead until it is).
pub fn outbox_filed(notes: &str, slug: &str, r: &str, profile: &str) -> Result<bool, String> {
    let b = board::read(notes, profile, &[]).ok_or("outbox-filed: notes board --json failed")?;
    let id = r.split_once(':').map_or(r, |(_, k)| k);
    let last = !board::outbox_writers(&b).contains(&slug.to_ascii_lowercase());
    let want = format!("outbox/{}", slug.to_ascii_lowercase());
    let mut ok = true;
    for row in board::open_rows(&b) {
        let (p, lane, i, rp) = (
            board::field(row, "project"),
            board::field(row, "lane"),
            board::field(row, "id"),
            board::field(row, "profile"),
        );
        let has = board::row_tags(row)
            .iter()
            .any(|t| t.to_ascii_lowercase() == want);
        if matches!(row.get("id"), None | Some(crate::json::Value::Null))
            || !has
            || i.is_empty()
            || i == id
        {
            continue;
        }
        let (after, remove) = (format!("after/{id}"), format!("outbox/{slug}"));
        let mut args: Vec<&str> = Vec::new();
        if !rp.is_empty() {
            args.extend(["--profile", &rp]);
        }
        args.extend(["ptask", &p]);
        args.extend((lane == "agent").then_some("--agent"));
        args.extend(["tag", "--add", &after]);
        if last {
            args.extend(["--remove", &remove]);
        }
        args.push(&i);
        if super::hold::run(notes, &args, &[]).0 == 0 {
            println!("{p}:{i} after/{id}");
        } else {
            eprintln!(
                "agent-queue: row {i} on {p} did not take #after/{id} for #outbox/{slug}: notes {}",
                args.join(" ")
            );
            ok = false;
        }
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hashtag_id_and_an_at_day_read_as_the_bash_regexes_did() {
        assert!(hashtag_id("ar-12.a/b_c") && !hashtag_id("a b") && !hashtag_id(""));
        assert!(
            at_day("at:2026-12-08T09:00")
                && !at_day("at:2026-12-08")
                && !at_day("at:2026-1-08T09:00")
        );
    }

    #[test]
    fn a_normal_or_low_item_waits_its_turn_and_an_urgent_one_starts() {
        assert!(waits_turn("x", "normal")
            .unwrap()
            .contains("x is normal priority"));
        assert!(waits_turn("x", "low").is_some());
        assert!(waits_turn("x", "high").is_none() && waits_turn("x", "urgent").is_none());
    }

    #[test]
    fn the_gate_row_hint_keeps_the_double_space_of_an_empty_flag() {
        let (hint, took) = gate_row(
            "/nonexistent-notes",
            "ar:ar-1",
            "",
            "human",
            &["after/x", "hold/y"],
        );
        assert_eq!(hint, "notes ptask ar  tag --add after/x --add hold/y ar-1");
        assert!(!took, "a notes that cannot start took nothing");
        let (hint, _) = gate_row("/nonexistent-notes", "ar:ar-1", "p", "agent", &["a"]);
        assert_eq!(hint, "notes --profile p ptask ar --agent tag --add a ar-1");
    }

    #[test]
    fn an_after_that_names_itself_or_no_item_is_refused() {
        let s = crate::test_util::Scratch::new("writers-after");
        crate::test_util::write(&s.0.join("queued/1-a.md"), "slug: a\n---\nt\n");
        assert!(check_after(&s.0, "a", "b").is_ok());
        assert!(check_after(&s.0, "a", "a")
            .unwrap_err()
            .contains("cannot wait on itself"));
        assert!(check_after(&s.0, "zz", "a")
            .unwrap_err()
            .contains("no item has that slug"));
    }
}
