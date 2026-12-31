//! `phases-resolve`: an item add --plan filed follows its plan's lines as they read now. The lines that
//! carry its board row's id (`<!-- row:<id> -->`, plan::at_row) are its phases wherever they sit and
//! however they read: `phases:` takes their numbers, and a queued item's `after:` the wait its first
//! line's marker gives ([`after_now`]), unless `keep-after` (a start, which judged the hold already). A
//! row no line carries leaves the item as it is and says so. Why: `phases: 5` went on naming phase 5
//! after the plan gained lines above it (ar-3190), and a marker edited from (after P3; ...) to
//! (independent; ...) left the item waiting on P3 (ar-7789).
//!
//! `phases-resolve <file> [keep-after] --held [--quiet] --glue <entry>`: one item, the caller holding
//! the exclusive lock. `phases-resolve --all --glue <entry>`:
//! every queued plan item, each under the lock taken here; fleet-dispatch reap runs it once a pass, and
//! it says only what it changed, as a line it cannot follow is said by show and the start.
//!
//! The plan is read by `<entry> glue plan-phases <plan>` (plan_phase_list, the checklist's one
//! reader), once per plan per call. The item's header is written in one rewrite (store/set.rs
//! write_header).
//!
//! Exit: 0 it wrote (the wrapper arms the store hook); 1 nothing to write; EX_DATAERR one item in two
//! active files; EX_IOERR a write that failed; EX_TEMPFAIL the lock stayed busy (--all).

use super::cli::{take_exclusive, twins, EX_DATAERR, EX_IOERR, EX_NO};
use super::gatetag::Gate;
use super::plan::{self, Phase};
use super::store;
use crate::store::set::write_header;
use fleet_base::call::Call;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub(crate) const OPS: [(&str, &[&str]); 1] =
    [("phases-resolve", &["--glue", "--held", "--quiet", "--all"])];

pub(crate) fn run(c: &Call) -> Result<i32, String> {
    let mut r = Resolver {
        dir: c.need("--dir")?.into(),
        glue: c.need("--glue")?.to_string(),
        quiet: c.flag("--quiet").is_some(),
        lists: HashMap::new(),
    };
    if c.flag("--all").is_some() {
        if !c.words.is_empty() || c.flag("--held").is_some() || r.quiet {
            return Err("usage: agent-queue phases-resolve --all".into());
        }
        r.quiet = true;
        return Ok(r.all(c).unwrap_or_else(|rc| rc));
    }
    let file = c.word(0, "an item file")?;
    let keep_after = match c.words.get(1).map(String::as_str) {
        None => false,
        Some("keep-after") if c.words.len() == 2 => true,
        _ => {
            return Err(
                "usage: phases-resolve <file> [keep-after] --held [--quiet] --glue <entry>".into(),
            )
        }
    };
    if c.flag("--held").is_none() {
        return Err(
            "phases-resolve: one item is resolved under the caller's exclusive lock (--held)"
                .into(),
        );
    }
    Ok(match r.item(Path::new(file), keep_after) {
        Ok(true) => 0,
        Ok(false) => EX_NO,
        Err(rc) => rc,
    })
}

struct Resolver {
    dir: PathBuf,
    glue: String,
    quiet: bool,
    /// Each plan's phase list, read once; None when it could not be read.
    lists: HashMap<String, Option<Rc<Vec<Phase>>>>,
}

/// What the header gets: the pairs, the keys dropped, and what is said once it is written.
#[derive(Default)]
struct Edit {
    pairs: Vec<(String, String)>,
    drop: Vec<&'static str>,
    said: Vec<String>,
}

impl Edit {
    fn set(&mut self, k: &str, v: String) {
        self.pairs.push((k.to_string(), v));
    }
}

/// The phases group `i` waits on, each by its first phase, as add --plan reads its marker:
/// (independent) none, (after N; ...) those.
fn want_of(groups: &[plan::Group], i: usize) -> Vec<String> {
    match groups[i].dep.as_str() {
        "base" => vec![],
        dep => dep
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect(),
    }
}

/// `after:` split into the entries outside the plan, kept as they are, and the phase numbers of the
/// plan's own siblings (`<sib_of><N>`, N a phase label such as `2` or `1b`).
fn split_sibs<'a>(after: &'a str, sib_of: &str) -> (Vec<String>, Vec<&'a str>) {
    let (mut keep, mut sib) = (Vec::new(), Vec::new());
    for s in after.split_whitespace() {
        match s.strip_prefix(sib_of) {
            Some(n) if plan::is_label(n) => sib.push(n),
            _ => keep.push(s.to_string()),
        }
    }
    (keep, sib)
}

impl Resolver {
    fn list(&mut self, plan: &str) -> Option<Rc<Vec<Phase>>> {
        let glue = &self.glue;
        self.lists
            .entry(plan.to_string())
            .or_insert_with(|| {
                let (rc, out) = super::hold::run(glue, &["glue", "plan-phases", plan], &[]);
                (rc == 0)
                    .then(|| plan::phases(&out).ok().map(Rc::new))
                    .flatten()
            })
            .clone()
    }

    /// Say a refusal to follow a line, unless quiet (the sweep).
    fn note(&self, e: &mut Edit, why: String) {
        if !self.quiet {
            e.said.push(why);
        }
    }

    /// One item: Ok(true) when it wrote.
    fn item(&mut self, f: &Path, keep_after: bool) -> Result<bool, i32> {
        let plan = store::field(f, "plan");
        let row = super::hold::item_row(&f.to_string_lossy());
        let id = row.rsplit(':').next().unwrap_or_default().to_string();
        if id.is_empty() || !Path::new(&plan).is_file() {
            return Ok(false);
        }
        let (cur, slug) = (store::field(f, "phases"), store::field(f, "slug"));
        let Some(list) = self.list(&plan) else {
            return Ok(false);
        };
        let mut e = Edit::default();
        let Some(now) = plan::at_row(&list, &id) else {
            self.note(&mut e, format!("agent-queue: {slug}: no line of {plan} carries its row {id} (a line deleted, or its <!-- row:{id} --> mark lost), so phases: {cur} is kept (put the mark back, or agent-queue set {slug} phases=<N>)"));
            return self.write(f, e);
        };
        if now != cur {
            e.set("phases", now.clone());
            e.said.push(format!(
                "agent-queue: {slug}: phases: {cur} -> {now}, where its lines sit in {plan} now"
            ));
        }
        let path = f.to_string_lossy();
        if !keep_after && store::state_of(&self.dir, &path) == "queued" {
            let first = now.split(' ').next().unwrap_or("");
            self.after_now(f, &plan, &list, first, &slug, &mut e)?;
            at_now(f, &plan, &list, first, &slug, &mut e);
        }
        self.write(f, e)
    }

    /// The edit written, then said; Ok(true) when there was one.
    fn write(&self, f: &Path, e: Edit) -> Result<bool, i32> {
        let wrote = !e.pairs.is_empty() || !e.drop.is_empty();
        if wrote {
            if let Err(err) = write_header(f, &e.pairs, &e.drop) {
                eprintln!("agent-queue: cannot write {}: {err}", f.display());
                return Err(EX_IOERR);
            }
        }
        for s in e.said {
            eprintln!("{s}");
        }
        Ok(wrote)
    }

    /// The phases the line of phase `first` waits on now, none to follow when its plan's markers do
    /// not parse (a reader is told why), the phase is in no open group (ticked or deferred), or its
    /// line has no marker: an item filed while an unmarked line waited on the phase before it keeps
    /// that wait, so an open chain is not released by the change that made unmarked lines wait on
    /// --after alone (ar-10422).
    fn wanted(
        &self,
        plan: &str,
        list: &[Phase],
        first: &str,
        slug: &str,
        e: &mut Edit,
    ) -> Option<Vec<String>> {
        let groups = match plan::groups(list) {
            Ok(g) => g,
            Err(why) => {
                self.note(e, format!("agent-queue: {slug}: after: is kept, as the markers of {plan} do not parse: --plan {plan}: could not read its Phases checklist: {why}"));
                return None;
            }
        };
        let i = groups
            .iter()
            .position(|g| g.phases.iter().any(|p| p.to_string() == first))
            .filter(|&i| groups[i].marked)?;
        Some(want_of(&groups, i))
    }

    /// A queued plan item's `after:` entries that name its plan's other phases (`<prefix>-p<N>`, the
    /// slugs add --plan gave them) become the wait its line's marker gives now, read by plan::groups as
    /// add --plan reads it: (independent) none, (after N; ...) phase N's item, no marker no change
    /// ([`Self::wanted`]). Entries outside the plan (--after, a board row) stay. A phase number names its slug
    /// only on a P<N>-labelled line, since an unlabelled line's number moves when lines go in above it;
    /// a named phase on an unlabelled line, or with no item (kept on its row, landed by another item),
    /// leaves `after:` as it is, and so does an `after:` set by hand (`after_by_hand:`, set), which the
    /// marker must not undo, and a plan copy that is not the one the item was filed from ([`behind`]).
    fn after_now(
        &self,
        f: &Path,
        plan: &str,
        list: &[Phase],
        first: &str,
        slug: &str,
        e: &mut Edit,
    ) -> Result<(), i32> {
        let Some((prefix, n)) = slug.rsplit_once("-p") else {
            return Ok(());
        };
        let by_hand = !store::field(f, "after_by_hand").is_empty();
        if !plan::is_label(first) || !plan::is_label(n) || prefix.is_empty() || by_hand {
            return Ok(());
        }
        let Some(want) = self.wanted(plan, list, first, slug, e) else {
            return Ok(());
        };
        let cur = store::field(f, "after");
        let sib_of = format!("{prefix}-p");
        let (mut keep, sib) = split_sibs(&cur, &sib_of);
        // Already the wait its line gives: nothing to map, and nothing said on every reap pass.
        let want_set: BTreeSet<&str> = want.iter().map(String::as_str).collect();
        if want_set == sib.iter().copied().collect() {
            return Ok(());
        }
        let shown = fleet_base::text::or_none(&cur);
        if let Some(why) = behind(f, plan, list, &sib) {
            self.note(
                e,
                format!("agent-queue: {slug}: after: {cur} is kept, as {plan} here {why}"),
            );
            return Ok(());
        }
        let labelled = plan::labelled(list);
        let labelled: BTreeSet<&str> = labelled.split(' ').collect();
        let mut sibs = Vec::new();
        for n in &want {
            let s = format!("{sib_of}{n}");
            if !labelled.contains(n.as_str()) || !self.has_item(&s)? {
                self.note(e, format!("agent-queue: {slug}: its line in {plan} waits on phase {n}, which has no P{n} label or no item {s}, so after: {shown} is kept"));
                return Ok(());
            }
            sibs.push(s);
        }
        keep.extend(sibs);
        let new = keep.join(" ");
        e.said.push(format!(
            "agent-queue: {slug}: after: {shown} -> {}, as its line in {plan} reads now",
            fleet_base::text::or_none(&new)
        ));
        if new.is_empty() {
            e.drop.push("after");
        } else {
            e.set("after", new);
        }
        Ok(())
    }

    /// find_item <slug> any under the held lock: an active copy, else a done one. Two active copies
    /// stop the call, as store_rc stopped the bash.
    fn has_item(&self, slug: &str) -> Result<bool, i32> {
        let copies = store::active_copies(&self.dir, slug);
        match copies.len() {
            0 => Ok(store::latest_done(&self.dir, slug).is_some()),
            1 => Ok(true),
            _ => {
                eprintln!("agent-queue: {}", twins(slug, &copies));
                Err(EX_DATAERR)
            }
        }
    }

    /// `--all`: every queued item with a plan:, each resolved under the exclusive lock.
    fn all(&mut self, c: &Call) -> Result<i32, i32> {
        let queued = self.dir.join("queued");
        let Ok(rd) = std::fs::read_dir(&queued) else {
            return Ok(0);
        };
        let mut files: Vec<PathBuf> = rd
            .filter_map(|d| d.ok().map(|d| d.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect();
        files.sort();
        let slugs: Vec<String> = files
            .iter()
            .filter(|f| !store::field(f, "plan").is_empty())
            .map(|f| store::field(f, "slug"))
            .filter(|s| !s.is_empty())
            .collect();
        for slug in slugs {
            let _held = match take_exclusive(c, &self.dir) {
                Ok(Ok(held)) => held,
                Ok(Err(busy)) => return Err(busy),
                Err(why) => {
                    eprintln!("agent-queue: store: {why}");
                    return Err(EX_IOERR);
                }
            };
            let copies = store::active_copies(&self.dir, &slug);
            if copies.len() > 1 {
                eprintln!("agent-queue: {}", twins(&slug, &copies));
                return Err(EX_DATAERR);
            }
            if let Some(f) = copies
                .first()
                .filter(|f| f.parent() == Some(queued.as_path()))
            {
                self.item(f, false)?;
            }
        }
        Ok(0)
    }
}

/// A queued plan item takes the dated `at:` hold its first line gives now (`(at ...)`, `#at/` or
/// words, plantags), when no `at:` it has holds as late, so a time written on the line after the
/// item was filed still holds it: ar-11799's was, and it started 23 hours early (ar-11861). A later
/// hold replaces the earlier dated ones; one the line no longer gives, or an earlier one, is left
/// as it is, since a hold is only ever released by its time. An `at:HH:MM` line hold is its filing
/// day's and is not carried.
fn at_now(f: &Path, plan: &str, list: &[Phase], first: &str, slug: &str, e: &mut Edit) {
    let Ok(groups) = plan::groups(list) else {
        return;
    };
    let Some(g) = groups
        .iter()
        .find(|g| g.phases.iter().any(|p| p.to_string() == first))
    else {
        return;
    };
    let tags = store::field(f, "tags");
    let Some(new) = held_to(&tags, &g.at) else {
        return;
    };
    e.said.push(format!(
        "agent-queue: {slug}: tags: {} -> {new}, as its line in {plan} holds it now",
        fleet_base::text::or_none(&tags)
    ));
    e.set("tags", new);
}

/// `tags` held to the dated `at` (`at:YYYY-MM-DDTHH:MM`, either spelling): None when `at` is no dated
/// hold or a dated at gate of `tags` holds as late already, else `tags` without its earlier dated ones
/// plus `at`, written in the board spelling (`at/YYYY-MM-DD/HHMM`).
fn held_to(tags: &str, at: &str) -> Option<String> {
    let dated = |t: &str| match Gate::parse(t) {
        Some(Gate::Moment(m)) => Some(m),
        _ => None,
    };
    let at_m = dated(at)?;
    if tags
        .split_whitespace()
        .any(|t| dated(t).is_some_and(|m| m >= at_m))
    {
        return None;
    }
    let mut out: Vec<String> = tags
        .split_whitespace()
        .filter(|t| dated(t).is_none())
        .map(String::from)
        .collect();
    out.push(Gate::Moment(at_m).board());
    Some(out.join(" "))
}

/// Why this host's copy of `plan` is not the one the item `f` was filed from: older than its
/// `queued:`, or with no line for a phase its `after:` names. The item syncs on store-sync's --now
/// write and the plan on its timer (ar-7949).
pub(super) fn behind(f: &Path, plan: &str, list: &[Phase], sib: &[&str]) -> Option<String> {
    let queued = store::field(f, "queued");
    let mtime = std::fs::metadata(plan)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    if let (Some(qs), Some(m)) = (fleet_base::clock::iso_epoch(&queued), mtime) {
        if m < qs {
            return Some(
                "is older than the item, so it is not the copy the item was filed from".into(),
            );
        }
    }
    let have: BTreeSet<String> = list.iter().map(|p| plan::n_text(&p.n)).collect();
    sib.iter()
        .find(|n| !have.contains(**n))
        .map(|n| format!("has no line for phase {n}, which after: waits on"))
}

#[cfg(test)]
mod tests {
    use super::super::cli::run;
    use fleet_base::test_util::{write, Scratch};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    const P4_OLD: &str = "P4: wire the inbox (after P3; needs the return path P3 adds)";

    #[test]
    fn a_sub_phase_sibling_is_a_sibling() {
        // ar-11893: P2 (after 1b; ...) is filed after: <prefix>-p1b, which is the plan's own wait.
        let (keep, sib) = super::split_sibs("pi5-p1b pi5-p2 ar-7 pi5-pfoo", "pi5-p");
        assert_eq!(sib, vec!["1b", "2"]);
        assert_eq!(keep, vec!["ar-7", "pi5-pfoo"]);
    }

    /// The queue at `<scratch>/q`, the plan at `<scratch>/mp.md`, and a glue entry whose
    /// `glue plan-phases <plan>` prints `<plan>.json`, the list plan_phase_list would give.
    struct World {
        s: Scratch,
        plan: String,
        glue: String,
    }

    fn world(name: &str) -> World {
        let s = Scratch::new(name);
        let plan = s.0.join("mp.md");
        write(&plan, "# mp\n");
        let glue = s.0.join("bin/agent-queue");
        write(&glue, "#!/bin/sh\ncat \"$3.json\"\n");
        fs::set_permissions(&glue, fs::Permissions::from_mode(0o755)).unwrap();
        World {
            plan: plan.display().to_string(),
            glue: glue.display().to_string(),
            s,
        }
    }

    impl World {
        fn q(&self) -> PathBuf {
            self.s.0.join("q")
        }

        /// The plan's open lines, each numbered by its P<N> label and carrying row `ar-<N>`, or the row
        /// named after a `|`.
        fn lines(&self, names: &[&str]) {
            let list: Vec<String> = names
                .iter()
                .map(|n| {
                    let num: String = n[1..].chars().take_while(char::is_ascii_digit).collect();
                    let (n, row) = n
                        .split_once('|')
                        .map_or((*n, format!("ar-{num}")), |(n, r)| (n, r.to_string()));
                    let (name, row) = (fleet_base::json::quote(n), fleet_base::json::quote(&row));
                    format!(r#"{{"state":"open","name":{name},"n":{num},"row":{row}}}"#)
                })
                .collect();
            write(
                Path::new(&format!("{}.json", self.plan)),
                &format!("[{}]", list.join(",")),
            );
        }

        /// An item add --plan filed for the line `key` read then: it works row `ar-<N>` of its P<N> label.
        fn item(&self, state: &str, slug: &str, phases: &str, key: &str, after: &str) -> PathBuf {
            let num: String = key[1..].chars().take_while(char::is_ascii_digit).collect();
            let after = if after.is_empty() {
                String::new()
            } else {
                format!("after: {after}\n")
            };
            let f = self.q().join(format!("{state}/20261206-100000-{slug}.md"));
            write(
                &f,
                &format!(
                    "slug: {slug}\nproject: game\n{after}plan: {}\nphases: {phases}\nrow: game:ar-{num}\nqueued: 2026-12-06T10:00:00Z\n---\nphase\nafter: body\n",
                    self.plan,
                ),
            );
            f
        }

        fn field(&self, state: &str, slug: &str, k: &str) -> String {
            let f = self.q().join(format!("{state}/20261206-100000-{slug}.md"));
            super::store::field(&f, k)
        }

        fn exit(&self, args: &[&str]) -> i32 {
            let mut v: Vec<String> = vec!["phases-resolve".into()];
            v.extend(args.iter().map(|a| a.to_string()));
            v.extend([
                "--dir".into(),
                self.q().display().to_string(),
                "--glue".into(),
                self.glue.clone(),
            ]);
            run(&v)
        }

        /// `--all`, which takes the lock itself.
        fn all(&self) -> i32 {
            let (cmd, caller) = (
                std::process::id().to_string(),
                std::os::unix::process::parent_id().to_string(),
            );
            let (miss, procs) = (self.s.0.join("miss.jsonl"), self.s.0.join("no-table"));
            self.exit(&[
                "--all",
                "--wait",
                "1",
                "--miss-log",
                miss.to_str().unwrap(),
                "--proc-locks",
                procs.to_str().unwrap(),
                "--cmd-pid",
                &cmd,
                "--caller-pid",
                &caller,
            ])
        }
    }

    /// The bats setup: P3 open, P4 and P5 after P3, P5's item running.
    fn mp(name: &str) -> World {
        let w = world(name);
        w.item("queued", "mp-p3", "3", "P3: the return path", "");
        w.item("queued", "mp-p4", "4", P4_OLD, "ext-1 mp-p3");
        w.item(
            "running",
            "mp-p5",
            "5",
            "P5: docs (after P3; needs the return path P3 adds)",
            "mp-p3",
        );
        w
    }

    #[test]
    fn a_marker_edit_moves_a_queued_items_after_and_back_and_leaves_a_running_one() {
        let w = mp("pr-marker");
        w.lines(&[
            "P3: the return path",
            "P4: wire the inbox (independent; the human wants it today)",
            "P5: docs (independent)",
        ]);
        assert_eq!(w.all(), 0);
        assert_eq!(w.field("queued", "mp-p4", "after"), "ext-1");
        assert_eq!(w.field("queued", "mp-p4", "phases"), "4");
        assert_eq!(w.field("running", "mp-p5", "after"), "mp-p3");
        let body = fs::read_to_string(w.q().join("queued/20261206-100000-mp-p4.md")).unwrap();
        assert!(body.ends_with("---\nphase\nafter: body\n"), "{body}");
        // A second pass has nothing to write.
        let f = w.item("queued", "mp-p4", "4", "P4: wire the inbox", "ext-1");
        assert_eq!(w.exit(&[f.to_str().unwrap(), "--held"]), super::EX_NO);
        // And back: the marker names P3 again.
        w.lines(&[
            "P3: the return path",
            "P4: wire the inbox (after P3; needs the return path P3 adds)",
            "P5: docs",
        ]);
        assert_eq!(w.all(), 0);
        assert_eq!(w.field("queued", "mp-p4", "after"), "ext-1 mp-p3");
    }

    #[test]
    fn a_time_written_on_the_line_after_filing_holds_the_queued_item() {
        // ar-11861: the hold went on P2's line in words after its item was filed.
        let w = world("pr-at");
        let f = w.item("queued", "mp-p2", "2", "P2: delete the picker", "");
        let f = f.to_str().unwrap();
        w.lines(&["P2: delete the picker, merge nothing before 2026-12-29 14:00"]);
        assert_eq!(w.exit(&[f, "--held"]), 0);
        assert_eq!(w.field("queued", "mp-p2", "tags"), "at/2026-12-29/1400");
        // A later time replaces it; an earlier one, or none, never releases it.
        w.lines(&["P2: delete the picker (at 2026-12-30 09:00)"]);
        assert_eq!(w.exit(&[f, "--held", "--quiet"]), 0);
        assert_eq!(w.field("queued", "mp-p2", "tags"), "at/2026-12-30/0900");
        for line in [
            "P2: delete the picker #at/2026-12-29/0900",
            "P2: delete the picker",
        ] {
            w.lines(&[line]);
            w.exit(&[f, "--held", "--quiet"]);
            assert_eq!(w.field("queued", "mp-p2", "tags"), "at/2026-12-30/0900");
        }
    }

    #[test]
    fn held_to_keeps_other_tags_and_a_later_hold() {
        use super::held_to;
        assert_eq!(
            held_to("needs:x at:09:00", "at:2026-12-30T09:00").as_deref(),
            Some("needs:x at:09:00 at/2026-12-30/0900")
        );
        assert_eq!(
            held_to("at:2026-12-29T09:00 a", "at:2026-12-30T09:00").as_deref(),
            Some("a at/2026-12-30/0900")
        );
        assert_eq!(held_to("at:2026-12-31T00:00", "at:2026-12-30T09:00"), None);
        // An item written in the board spelling holds the same.
        assert_eq!(held_to("at/2026-12-31/0000", "at:2026-12-30T09:00"), None);
        assert_eq!(
            held_to("at/2026-12-29/0900 a", "at:2026-12-30T09:00").as_deref(),
            Some("a at/2026-12-30/0900")
        );
        assert_eq!(
            held_to("", "at:09:00"),
            None,
            "a day-relative line hold is not carried"
        );
        assert_eq!(held_to("", ""), None);
    }

    #[test]
    fn an_after_emptied_by_its_marker_is_dropped_and_keep_after_leaves_it() {
        let w = world("pr-drop");
        w.item("queued", "mp-p3", "3", "P3: the return path", "");
        let f = w.item("queued", "mp-p4", "4", P4_OLD, "mp-p3");
        w.lines(&["P3: the return path", "P4: wire the inbox (independent)"]);
        let f = f.to_str().unwrap();
        assert_eq!(
            w.exit(&[f, "keep-after", "--held"]),
            super::EX_NO,
            "its row's line is still P4"
        );
        assert_eq!(w.field("queued", "mp-p4", "after"), "mp-p3");
        assert_eq!(w.exit(&[f, "--held", "--quiet"]), 0);
        let text = fs::read_to_string(f).unwrap();
        assert!(
            !text.split("---").next().unwrap().contains("after:"),
            "{text}"
        );
        assert!(text.ends_with("after: body\n"), "{text}");
    }

    #[test]
    fn an_after_set_by_hand_a_line_gone_and_an_older_copy_keep_the_item() {
        let w = mp("pr-keep");
        w.lines(&[
            "P3: the return path",
            "P4: wire the inbox (independent)",
            "P5: docs",
        ]);
        let f = w.q().join("queued/20261206-100000-mp-p4.md");
        let text = fs::read_to_string(&f).unwrap();
        write(&f, &text.replace("---\n", "after_by_hand: 1\n---\n"));
        assert_eq!(w.all(), 0);
        assert_eq!(w.field("queued", "mp-p4", "after"), "ext-1 mp-p3");

        // Its row's line gone: nothing written, said or not.
        w.lines(&["P3: the return path", "P5: docs"]);
        let g = w.item("queued", "mp-p4", "4", P4_OLD, "ext-1 mp-p3");
        let g = g.to_str().unwrap();
        assert_eq!(w.exit(&[g, "--held", "--quiet"]), super::EX_NO);
        assert_eq!(w.exit(&[g, "--held"]), super::EX_NO);

        // A plan copy older than the item: after: stays, and the row's line is still P4: nothing to write.
        w.lines(&["P3: the return path", "P4: wire the inbox (independent)"]);
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_765_000_000);
        fs::File::options()
            .write(true)
            .open(&w.plan)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert_eq!(w.exit(&[g, "--held"]), super::EX_NO);
        assert_eq!(w.field("queued", "mp-p4", "after"), "ext-1 mp-p3");
    }

    #[test]
    fn a_line_renumbered_and_reworded_is_found_by_its_row() {
        let w = world("pr-row");
        let f = w.item("queued", "mp-p4", "4", "P4: wire the inbox", "");
        w.lines(&[
            "P3: the return path",
            "P4: a step inserted above it|ar-9",
            "P5: wire every inbox, reworded|ar-4",
        ]);
        let f = f.to_str().unwrap();
        assert_eq!(w.exit(&[f, "--held", "--quiet"]), 0);
        assert_eq!(w.field("queued", "mp-p4", "phases"), "5");
        // NEGATIVE CONTROL: the words and the number of the line it was filed for move nothing.
        w.lines(&["P3: the return path", "P4: wire the inbox|ar-9"]);
        assert_eq!(w.exit(&[f, "--held", "--quiet"]), super::EX_NO);
        assert_eq!(w.field("queued", "mp-p4", "phases"), "5");
    }

    #[test]
    fn an_unmarked_line_keeps_the_after_it_was_filed_with() {
        // Filed while unmarked lines chained: the place of the line is no wait now, but the filed
        // after: stays (ar-10422). NEGATIVE CONTROL: (independent) on the same line drops it.
        let w = world("pr-unmarked");
        w.item("queued", "mp-p3", "3", "P3: the return path", "");
        let f = w.item("queued", "mp-p4", "4", "P4: wire the inbox", "mp-p3");
        w.lines(&["P3: the return path", "P4: wire the inbox"]);
        let f = f.to_str().unwrap();
        assert_eq!(w.exit(&[f, "--held"]), super::EX_NO);
        assert_eq!(w.field("queued", "mp-p4", "after"), "mp-p3");
        w.lines(&["P3: the return path", "P4: wire the inbox (independent)"]);
        assert_eq!(w.exit(&[f, "--held"]), 0);
        assert_eq!(w.field("queued", "mp-p4", "after"), "");
    }

    #[test]
    fn a_wait_on_a_phase_with_no_item_or_twins_keeps_or_stops() {
        let w = world("pr-noitem");
        let f = w.item("queued", "mp-p4", "4", "P4: wire the inbox", "");
        w.lines(&["P3: the return path", P4_OLD]);
        let f = f.to_str().unwrap();
        assert_eq!(w.exit(&[f, "--held"]), super::EX_NO, "no item mp-p3");
        w.item("queued", "mp-p3", "3", "P3: the return path", "");
        let twin = w.q().join("running/20261207-100000-mp-p3.md");
        write(&twin, "slug: mp-p3\n---\n");
        assert_eq!(w.exit(&[f, "--held"]), super::EX_DATAERR);
        assert_eq!(w.field("queued", "mp-p4", "after"), "");
        fs::remove_file(twin).unwrap();
        assert_eq!(w.exit(&[f, "--held"]), 0);
        assert_eq!(w.field("queued", "mp-p4", "after"), "mp-p3");
    }

    #[test]
    fn a_stale_plan_copy_says_why_it_keeps_after_and_a_newer_one_drops_a_wait() {
        let w = world("pr-stale");
        let after = "mp-p12 mp-p13 mp-p14";
        let f = w.item("queued", "mp-p7", "7", "P7: re-measure", after);
        for n in ["12", "13", "14"] {
            let key = format!("P{n}: fix {n}");
            w.item("queued", &format!("mp-p{n}"), n, &key, "");
        }
        let sib = ["12", "13", "14"];
        let behind = |w: &World| {
            let text = fs::read_to_string(format!("{}.json", w.plan)).unwrap();
            let list = super::plan::phases(&text).unwrap();
            super::behind(&f, &w.plan, &list, &sib)
        };

        // Written after the item, with no line for the phases after: names (ar-7949).
        w.lines(&["P7: re-measure (independent)"]);
        let why = behind(&w).unwrap();
        assert!(why.starts_with("has no line for phase 12"), "{why}");
        assert_eq!(w.all(), 0);
        assert_eq!(w.field("queued", "mp-p7", "after"), after);

        // On the newer copy, an edit that drops one wait of several clears it (ar-7789).
        let lines = |seven: &str| {
            w.lines(&[
                "P12: fix 12 (independent)",
                "P13: fix 13 (independent)",
                "P14: fix 14 (independent)",
                seven,
            ]);
        };
        lines("P7: re-measure (after P12, P13, P14; needs the count)");
        assert_eq!(behind(&w), None);
        assert_eq!(w.all(), 0);
        assert_eq!(w.field("queued", "mp-p7", "after"), after);
        lines("P7: re-measure (after P13, P14; needs the count)");
        assert_eq!(w.all(), 0);
        assert_eq!(w.field("queued", "mp-p7", "after"), "mp-p13 mp-p14");

        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_765_000_000);
        let plan = fs::File::options().write(true).open(&w.plan).unwrap();
        plan.set_modified(old).unwrap();
        let why = behind(&w).unwrap();
        assert!(why.starts_with("is older than the item"), "{why}");
    }

    #[test]
    fn the_op_refuses_a_call_it_cannot_make() {
        let w = mp("pr-usage");
        w.lines(&["P3: the return path"]);
        let f = w.q().join("queued/20261206-100000-mp-p4.md");
        let f = f.to_str().unwrap();
        assert_ne!(w.exit(&[f]), 0, "one item needs --held");
        assert_ne!(w.exit(&[f, "keep", "--held"]), 0);
        assert_ne!(w.exit(&["--all", "--held"]), 0);
        assert_eq!(w.exit(&[f, "--held"]), super::EX_NO);
    }
}
