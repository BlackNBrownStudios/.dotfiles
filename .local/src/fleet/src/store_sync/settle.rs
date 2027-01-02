//! The settles of a conflicted merge-tree run that no merge driver sees, for the engine's merge_settle and
//! merge_ref (`merge.rs`): a conflict on a `merge=lease` path, a queue item closed or moved on one side and moved
//! or edited on the other, and the chain record of the open copies such a merge dropped.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::{merge_item, twins, Ctx};

/// merge-tree's `--name-only` output: its tree, then each conflict path (blank lines dropped).
fn parse(out: &str) -> (String, Vec<String>) {
    let mut ls = out.lines();
    let tree = ls.next().unwrap_or("").to_string();
    (
        tree,
        ls.filter(|l| !l.is_empty()).map(String::from).collect(),
    )
}

/// The index entry `<rev>:<path>` holds, as `(mode, blob)`; `None` when the rev lacks it.
fn entry(ctx: &Ctx, rev: &str, path: &str) -> Option<(String, String)> {
    let l = ctx.text(&["ls-tree", rev, "--", path], None)?;
    let mut w = l.split_whitespace();
    let mode = w.next()?.to_string();
    w.next()?;
    Some((mode, w.next()?.to_string()))
}

/// Put `<rev>:<path>` in the index `idx` at `at` (none when the rev lacks it); false on a git failure.
fn put(ctx: &Ctx, idx: &Path, rev: &str, path: &str, at: &str) -> bool {
    match entry(ctx, rev, path) {
        Some((mode, blob)) => add(ctx, idx, &mode, &blob, at),
        None => true,
    }
}

fn add(ctx: &Ctx, idx: &Path, mode: &str, blob: &str, at: &str) -> bool {
    let info = format!("{mode},{blob},{at}");
    ctx.run(&["update-index", "--add", "--cacheinfo", &info], Some(idx))
        .is_some()
}

fn remove(ctx: &Ctx, idx: &Path, paths: &[&str]) -> bool {
    let mut a = vec!["update-index", "--force-remove", "--"];
    a.extend_from_slice(paths);
    ctx.run(&a, Some(idx)).is_some()
}

/// settle_lease: the merge-tree output again, its tree with each conflict on a `merge=lease` path settled by the
/// lease rule (`theirs`: another machine holds the lease) and those paths gone from its list: the winning side's copy
/// stands whole, or stays deleted when that side deleted it. A delete against an edit never reaches a merge driver,
/// so the holder's delete of a stale bench/chain.<epoch>.counts against a worker's edit stopped ctl-hel1's sync until
/// a hand merge (2026-12-17, ar-10158). `None` when no conflict is on a lease path, or one is a directory on a side
/// (a file/directory clash is a person's call).
pub(super) fn settle_lease(ctx: &Ctx, rf: &str, out: &str, theirs: bool) -> Option<Vec<String>> {
    let (tree, mut paths) = parse(out);
    paths.sort();
    paths.dedup();
    if paths.is_empty() {
        return None;
    }
    let mut a = vec!["check-attr", "merge", "--"];
    a.extend(paths.iter().map(String::as_str));
    let attrs = ctx.text(&a, None)?;
    let lease: Vec<&str> = attrs
        .lines()
        .filter_map(|l| l.rsplit_once(": merge: "))
        .filter(|(_, v)| *v == "lease")
        .map(|(p, _)| p)
        .collect();
    if lease.is_empty() {
        return None;
    }
    for p in &lease {
        for t in ["HEAD", rf] {
            let kind = ctx.text(&["cat-file", "-t", &format!("{t}:{p}")], None);
            if kind.is_some_and(|k| k != "blob") {
                return None;
            }
        }
    }
    let win = if theirs { rf } else { "HEAD" };
    let idx = ctx.scratch()?;
    let idx_file = idx.join("index");
    let i = idx_file.as_path();
    ctx.run(&["read-tree", &tree], Some(i))?;
    if !remove(ctx, i, &lease) || !lease.iter().all(|p| put(ctx, i, win, p, p)) {
        return None;
    }
    let t = ctx.text(&["write-tree"], Some(i))?;
    ctx.log(
        false,
        &format!(
            "merge: settled {} by the lease rule, keeping {win}'s side",
            lease.join(" ")
        ),
    );
    let mut lines = vec![t];
    lines.extend(
        paths
            .iter()
            .filter(|p| !lease.contains(&p.as_str()))
            .cloned(),
    );
    Some(lines)
}

/// The state of a queue item path, `queue/<queued|running|review>/<name>.md` or `queue/done/<day>/<name>.md`, with
/// its file name; `None` for any other path.
fn item_state(p: &str) -> Option<(&str, &str)> {
    let rest = p.strip_prefix("queue/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let (state, name) = match parts.as_slice() {
        [s @ ("queued" | "running" | "review"), n] => (*s, *n),
        ["done", d, n] if !d.is_empty() => ("done", *n),
        _ => return None,
    };
    (name.len() > 3 && name.ends_with(".md")).then_some((state, name))
}

/// state_rank: queued 0, running 1, review 2 (the worker's move past dispatch's, ar-3439), done 3.
fn state_rank(p: &str) -> Option<u8> {
    [
        "queue/queued/",
        "queue/running/",
        "queue/review/",
        "queue/done/",
    ]
    .iter()
    .position(|s| p.starts_with(s))
    .map(|r| r as u8)
}

/// item_path: the one path under queue/ (open or closed) that holds the file `name` at `rev`; `None` when none or
/// more than one does.
fn item_path(ctx: &Ctx, rev: &str, name: &str) -> Option<String> {
    let hits: Vec<String> = ctx
        .paths(rev, "queue/")
        .into_iter()
        .filter(|p| item_state(p).is_some_and(|(_, n)| n == name))
        .collect();
    (hits.len() == 1).then(|| hits[0].clone())
}

/// How settle_closes settles one moved item: merged through merge-item (`whole` false) or the winner kept whole,
/// with each side's rev and path and the base's path.
#[derive(Debug, PartialEq)]
struct Move {
    whole: bool,
    side: String,
    win: String,
    other: String,
    lose: String,
    bp: String,
}

/// move_winner: the settle of the item `name` that HEAD and `rf` each hold once, at two paths, with every conflict
/// path of it among those and the base's. A side that left it where the base had it loses to the move, merged
/// (ar-4101); two moves settle to the furthest state (ar-7188), whole when it is a close, merged when both are open
/// (ar-9075). A closed item both sides reopened settles to the furthest state too, since every open state ranks below
/// its base and that is no move back (ar-13548: ar-12226, queued/ on one host and running/ on the other, held every
/// dispatch fill), merged against the close less its run headers ([`put_merged`]). A move back toward queued, or two
/// copies in one state, is a decision: `None`.
fn move_winner(ctx: &Ctx, rf: &str, mb: &str, name: &str, paths: &[String]) -> Option<Move> {
    let hp = item_path(ctx, "HEAD", name)?;
    let rp = item_path(ctx, rf, name)?;
    let bp = item_path(ctx, mb, name)?;
    if hp == rp
        || paths
            .iter()
            .any(|q| agent_core::caller::base(q) == name && *q != hp && *q != rp && *q != bp)
    {
        return None;
    }
    let mv = |whole, head_wins: bool| {
        let (h, r) = (
            ("HEAD".to_string(), hp.clone()),
            (rf.to_string(), rp.clone()),
        );
        let ((side, win), (other, lose)) = if head_wins { (h, r) } else { (r, h) };
        Some(Move {
            whole,
            side,
            win,
            other,
            lose,
            bp: bp.clone(),
        })
    };
    if hp == bp {
        return mv(false, false);
    }
    if rp == bp {
        return mv(false, true);
    }
    let (rh, rr, rb) = (state_rank(&hp)?, state_rank(&rp)?, state_rank(&bp)?);
    let reopened = rb == 3 && rh < 3 && rr < 3;
    if rh == rr || !reopened && (rb >= rh || rb >= rr) {
        return None;
    }
    mv(rh == 3 || rr == 3, rh > rr)
}

/// settle_closes: the merge commit of HEAD and `rf` whose every conflict is either:
/// - a queue item one side closed and the other moved to another open state, a rename/rename no driver sees
///   (canary-flee-3be2, ar-3439): the close wins whole, the rule merge-item applies to two closes;
/// - a queue item one side moved and the other edited in place where git's rename detector missed the move (ar-4101):
///   the two copies go through merge-item with the moved one as ours;
/// - a queue item both sides moved off its base path: the furthest state wins (done > review > running > queued), a
///   close whole, an open copy through merge-item as ours (hc-1428, ar-7188; ar-9075), a closed item both sides
///   reopened included (ar-13548);
/// - a queued twin one side kept as slug_twins' oldest name, whose dropped copy the other side started or closed
///   (twins::conflict_twins): the twin goes and the moved copy stays whole (ar-11323).
///
/// `None`, with nothing written but objects and merge-item's lost/ copy, when any conflict is another kind.
pub(super) fn settle_closes(ctx: &Ctx, rf: &str, out: &str, msg: &str) -> Option<String> {
    let (tree, paths) = parse(out);
    if paths.is_empty() {
        return None;
    }
    let mut done_at = closes(ctx, rf, &paths)?;
    let twin_names = twin_closes(ctx, rf, &tree, &paths, &mut done_at);
    let mut mb: Option<String> = None;
    let moves = merged_moves(ctx, rf, &paths, &done_at, &twin_names, &mut mb)?;
    let idx = ctx.scratch()?;
    let idx_file = idx.join("index");
    let i = idx_file.as_path();
    ctx.run(&["read-tree", &tree], Some(i))?;
    let all: Vec<&str> = paths.iter().map(String::as_str).collect();
    if !remove(ctx, i, &all) {
        return None;
    }
    let mut keep: Vec<&str> = Vec::new();
    for (name, side, p) in &done_at {
        keep.push(name);
        if !put(ctx, i, side, p, p) {
            return None;
        }
    }
    for (name, m) in &moves {
        // A clean side of the merge put the winner's or loser's path in the tree: neither may stay as it is.
        if !remove(ctx, i, &[&m.win, &m.lose, &m.bp]) {
            return None;
        }
        keep.push(name);
        if m.whole {
            if !put(ctx, i, &m.side, &m.win, &m.win) {
                return None;
            }
        } else {
            put_merged(ctx, i, m, mb.as_deref()?)?;
        }
    }
    let t = ctx.text(&["write-tree"], Some(i))?;
    let how = if moves.is_empty() && twin_names.is_empty() {
        "the close kept for"
    } else {
        "settled"
    };
    let mut m = format!("{msg}, {how} {}", keep.join(" "));
    if !twin_names.is_empty() {
        m.push_str(&format!(", a twin dropped: {}", twin_names.join(" ")));
    }
    ctx.text(&["commit-tree", &t, "-p", "HEAD", "-p", rf, "-m", &m], None)
        .filter(|c| !c.is_empty())
}

/// A close kept whole: (item file name, side, path).
type Close = (String, String, String);

fn has(d: &[Close], n: &str) -> bool {
    d.iter().any(|(x, _, _)| x == n)
}

/// The closes among the conflict `paths`, in the order found; `None` when a path is no queue item, or when both
/// sides closed one item (merge-item's call, made already: one it refused stays a conflict).
fn closes(ctx: &Ctx, rf: &str, paths: &[String]) -> Option<Vec<Close>> {
    let mut done_at: Vec<Close> = Vec::new();
    for p in paths {
        let (state, name) = item_state(p)?;
        if state != "done" {
            continue;
        }
        for side in ["HEAD", rf] {
            if !ctx.exists(&format!("{side}:{p}")) {
                continue;
            }
            if has(&done_at, name) {
                return None;
            }
            done_at.push((name.into(), side.into(), p.clone()));
        }
    }
    Some(done_at)
}

/// The queued twins among the conflict paths (twins::conflict_twins): each moved copy joins `done_at` to stay whole;
/// returns the dropped twins' names.
fn twin_closes(
    ctx: &Ctx,
    rf: &str,
    tree: &str,
    paths: &[String],
    done_at: &mut Vec<Close>,
) -> Vec<String> {
    let mut twin_names: Vec<String> = Vec::new();
    for l in twins::conflict_twins(ctx, rf, tree, paths) {
        let mut w = l.splitn(3, ' ');
        let (Some(p), Some(side), Some(at)) = (w.next(), w.next(), w.next()) else {
            continue;
        };
        twin_names.push(agent_core::caller::base(p).into());
        let at_name = agent_core::caller::base(at);
        if !has(done_at, at_name) {
            done_at.push((at_name.into(), side.into(), at.into()));
        }
    }
    twin_names
}

/// The move winner of each conflict path that is no close and no twin, by item file name; `mb` is set to the one
/// merge base on the first. `None` on a criss-cross (merge-tree merges it against a virtual base this cannot read) or
/// a conflict move_winner cannot settle.
fn merged_moves(
    ctx: &Ctx,
    rf: &str,
    paths: &[String],
    done_at: &[Close],
    twin_names: &[String],
    mb: &mut Option<String>,
) -> Option<Vec<(String, Move)>> {
    let mut moves: Vec<(String, Move)> = Vec::new();
    for p in paths {
        let name = agent_core::caller::base(p);
        if has(done_at, name)
            || moves.iter().any(|(n, _)| n == name)
            || twin_names.iter().any(|n| n == name)
        {
            continue;
        }
        if mb.is_none() {
            *mb = Some(
                ctx.text(&["merge-base", "--all", "HEAD", rf], None)
                    .filter(|m| !m.contains('\n'))?,
            );
        }
        let m = move_winner(ctx, rf, mb.as_deref()?, name, paths)?;
        moves.push((name.into(), m));
    }
    Some(moves)
}

/// An open move's two copies merged by merge-item with the winner as ours, the result added at the winner's path to
/// the index `i`. Of a closed item both sides reopened, the base goes in less the headers a requeue drops: the close
/// still names its last run, so the queued side's cleared `session:` would read as the change and leave a running item
/// with no session (ar-13548).
fn put_merged(ctx: &Ctx, i: &Path, m: &Move, mb: &str) -> Option<()> {
    let tmp = ctx.scratch()?;
    let f = |n: &str| tmp.join(n);
    let mut base = ctx.cat(&format!("{mb}:{}", m.bp)).unwrap_or_default();
    if state_rank(&m.bp)? == 3 && state_rank(&m.lose)? < 3 {
        base = twins::drop_headers(b"", &base);
    }
    let ours = ctx.cat(&format!("{}:{}", m.side, m.win))?;
    let theirs = ctx.cat(&format!("{}:{}", m.other, m.lose))?;
    for (n, b) in [("base", &base), ("ours", &ours), ("theirs", &theirs)] {
        std::fs::write(f(n), b).ok()?;
    }
    if merge_item::merge(ctx, &f("base"), &f("ours"), &f("theirs"), &m.win) != 0 {
        return None;
    }
    let ours = f("ours");
    let blob = ctx.text(&["hash-object", "-w", "--", ours.to_str()?], None)?;
    let mode = entry(ctx, &m.side, &m.win).map_or("100644".into(), |(mode, _)| mode);
    add(ctx, i, &mode, &blob, &m.win).then_some(())
}

/// record_kept_closes: one chain record line (item-moved to done) for each item whose open copy among `dropped` (one
/// a line) the merge of HEAD and `rf` dropped beside its close, read from the newest close HEAD now holds. The dropped
/// move was written to the record when it was made, often after the close it lost to, so without this line the
/// record holds the item open while the queue holds it done (fleet-bench pipeline drift). A move to the step an item
/// is at is no step (notes-cli steps.rs), so a close the record holds already is not counted twice. Why: razer-laptop
/// closed after-deploy-3792-ce29a78-dotfiles, the fleet home's reap requeued its stale copy, and the record kept it
/// queued (ar-6542).
pub(super) fn record_kept_closes(ctx: &Ctx, rf: &str, dropped: &str) {
    if dropped.trim().is_empty() {
        return;
    }
    let mut done = ctx.paths("HEAD", "queue/done");
    done.sort();
    let closes: HashMap<&str, &str> = done
        .iter()
        .map(|p| (agent_core::caller::base(p), p.as_str()))
        .collect();
    let Some(dir) = ctx.scratch() else { return };
    let f = dir.join("item");
    let mut seen = HashSet::new();
    for p in dropped.lines() {
        let Some((st @ ("queued" | "running" | "review"), n)) = item_state(p) else {
            continue;
        };
        // A rename/rename lists the base path too, which neither side holds: no copy was dropped there.
        if !ctx.exists(&format!("HEAD^1:{p}")) && !ctx.exists(&format!("{rf}:{p}")) {
            continue;
        }
        let Some(close) = closes.get(n).filter(|_| !seen.contains(n)) else {
            continue;
        };
        let Some(body) = ctx.cat(&format!("HEAD:{close}")) else {
            continue;
        };
        if std::fs::write(&f, body).is_err() {
            continue;
        }
        let get = |k: &str| fleet_store::queue::store::field(&f, k);
        let slug = get("slug");
        if slug.is_empty() {
            continue;
        }
        seen.insert(n);
        let why = format!(
            "{st} -> done ({}): store-sync kept the close over this stale copy",
            get("status")
        );
        let (pr, sha) = (get("pr"), get("merged"));
        fleet_store::queue::itemevent::chain_event(
            "queue",
            "item-moved",
            &get("project"),
            &get("title"),
            &[
                ("--item", &slug),
                ("--pr", &pr),
                ("--sha", &sha),
                ("--to", "done"),
                ("--why", &why),
            ],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::{command, git};
    use fleet_base::test_util::Scratch;

    struct Repo(Scratch);

    impl Repo {
        fn new(tag: &str) -> Repo {
            let r = Repo(Scratch::new(&format!("settle-{tag}")));
            r.git(&["init", "-q", "-b", "master"]);
            // settle_closes runs the store's own git, which reads the repo's identity.
            r.git(&["config", "user.email", "t@t"]);
            r.git(&["config", "user.name", "t"]);
            r
        }
        fn git(&self, a: &[&str]) -> String {
            git(&*self.0, a)
        }
        fn write(&self, p: &str, s: &str) {
            let f = self.0.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        }
        fn commit(&self, m: &str) -> String {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-qm", m]);
            self.git(&["rev-parse", "HEAD"])
        }
        fn mv(&self, from: &str, to: &str) {
            std::fs::create_dir_all(self.0.join(to).parent().unwrap()).unwrap();
            self.git(&["mv", from, to]);
        }
        fn ctx(&self) -> Ctx {
            Ctx {
                store: self.0.to_path_buf(),
                sync_dir: self.0.join(".git/sync"),
                host: "t".into(),
                name: "agent".into(),
            }
        }
        /// merge-tree of HEAD and `rf`, as the engine runs it.
        fn merge_tree(&self, rf: &str) -> String {
            let a = [
                "merge-tree",
                "--write-tree",
                "--name-only",
                "--no-messages",
                "HEAD",
                rf,
            ];
            let o = fleet_base::output(&mut command(&*self.0, &a)).unwrap();
            String::from_utf8_lossy(&o.stdout).into_owned()
        }
    }

    #[test]
    fn a_queue_path_is_its_state_and_name_and_ranks_by_state() {
        assert_eq!(item_state("queue/running/a.md"), Some(("running", "a.md")));
        assert_eq!(
            item_state("queue/done/2026-12-30/a.md"),
            Some(("done", "a.md"))
        );
        assert_eq!(item_state("queue/done/a.md"), None);
        assert_eq!(item_state("queue/queued/x/a.md"), None);
        assert_eq!(item_state("queue/log.txt"), None);
        assert_eq!(state_rank("queue/queued/a.md"), Some(0));
        assert_eq!(state_rank("queue/review/a.md"), Some(2));
        assert_eq!(state_rank("queue/done/d/a.md"), Some(3));
        assert_eq!(state_rank("asks/a.md"), None);
    }

    #[test]
    fn item_path_is_the_one_copy_and_none_for_two() {
        let r = Repo::new("ip");
        r.write("queue/queued/a.md", "slug: a\n---\n");
        r.write("queue/running/b.md", "slug: b\n---\n");
        r.write("queue/done/2026-12-30/b.md", "slug: b\n---\n");
        r.commit("one");
        let c = r.ctx();
        assert_eq!(
            item_path(&c, "HEAD", "a.md").as_deref(),
            Some("queue/queued/a.md")
        );
        assert_eq!(item_path(&c, "HEAD", "b.md"), None);
        assert_eq!(item_path(&c, "HEAD", "c.md"), None);
    }

    const LONG: &str = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\n";

    /// A base with item a queued, HEAD and branch `other` each moving or editing it.
    fn forked(tag: &str, head: impl Fn(&Repo), other: impl Fn(&Repo)) -> (Repo, String) {
        let r = Repo::new(tag);
        r.write(
            "queue/queued/a.md",
            &format!("slug: a\nstatus: \n---\n{LONG}"),
        );
        let base = r.commit("base");
        r.git(&["checkout", "-qb", "other"]);
        other(&r);
        r.commit("other");
        r.git(&["checkout", "-q", "master"]);
        head(&r);
        r.commit("head");
        (r, base)
    }

    #[test]
    fn move_winner_takes_the_move_over_an_edit_and_the_furthest_of_two_moves() {
        let (r, base) = forked(
            "mw1",
            |r| r.mv("queue/queued/a.md", "queue/running/a.md"),
            |r| r.write("queue/queued/a.md", "slug: a\nstatus: \n---\nedited\n"),
        );
        let c = r.ctx();
        let p = vec!["queue/queued/a.md".to_string()];
        let m = move_winner(&c, "other", &base, "a.md", &p).unwrap();
        assert_eq!(
            (m.whole, m.side.as_str(), m.win.as_str()),
            (false, "HEAD", "queue/running/a.md")
        );
        assert_eq!(
            (m.other.as_str(), m.lose.as_str()),
            ("other", "queue/queued/a.md")
        );

        let (r, base) = forked(
            "mw2",
            |r| r.mv("queue/queued/a.md", "queue/running/a.md"),
            |r| r.mv("queue/queued/a.md", "queue/done/2026-12-30/a.md"),
        );
        let m = move_winner(&r.ctx(), "other", &base, "a.md", &[]).unwrap();
        assert_eq!((m.whole, m.side.as_str()), (true, "other"));
        assert_eq!(m.win, "queue/done/2026-12-30/a.md");

        let (r, base) = forked(
            "mw3",
            |r| r.mv("queue/queued/a.md", "queue/running/a.md"),
            |r| r.mv("queue/queued/a.md", "queue/running/a.md"),
        );
        assert_eq!(move_winner(&r.ctx(), "other", &base, "a.md", &[]), None);
    }

    /// A closed item a that still names its last session, which HEAD and branch `other` each reopen at a path: a
    /// queued copy clears the session and takes a tag, and one further along keeps the session and takes a PR.
    fn reopened(tag: &str, head: &str, other: &str) -> (Repo, String) {
        const CLOSED: &str = "queue/done/2026-12-31/a.md";
        // A body longer than the headers, so git pairs both moves as renames.
        let text = |f: &str| format!("slug: a\n{f}---\n{}", LONG.repeat(5));
        let open = |p: &str| {
            match p.contains("/queued/") {
            true => text("tags: x asked\nnote: promoted again\nrequeued: 2027-01-02T08:04:11Z\n"),
            false => text(
                "tags: x\nnote: resumed\nsession: s\nstarted: 2026-12-31T23:20:46Z\nopen_pr: o/r#7\n",
            ),
        }
        };
        let r = Repo::new(tag);
        r.write(
            CLOSED,
            &text("tags: x\nsession: s\nstarted: 2026-12-31T23:20:46Z\nstatus: cancelled\n"),
        );
        let base = r.commit("base");
        r.git(&["checkout", "-qb", "other"]);
        r.mv(CLOSED, other);
        r.write(other, &open(other));
        r.commit("other");
        r.git(&["checkout", "-q", "master"]);
        r.mv(CLOSED, head);
        r.write(head, &open(head));
        r.commit("head");
        (r, base)
    }

    #[test]
    fn a_closed_item_two_hosts_reopened_settles_to_the_furthest_with_both_sides_edits() {
        let (q, run, rev) = (
            "queue/queued/a.md",
            "queue/running/a.md",
            "queue/review/a.md",
        );
        for (tag, head, other, side, win) in [
            ("ro1", q, run, "other", run),
            ("ro2", q, rev, "other", rev),
            ("ro3", rev, q, "HEAD", rev),
        ] {
            let (r, base) = reopened(tag, head, other);
            let c = r.ctx();
            let m = move_winner(&c, "other", &base, "a.md", &[]).unwrap();
            assert_eq!(
                (m.whole, m.side.as_str(), m.win.as_str()),
                (false, side, win)
            );
            let out = r.merge_tree("other");
            let commit = settle_closes(&c, "other", &out, "merge").expect("settled");
            assert_eq!(c.paths(&commit, "queue/"), [win], "one copy is left");
            let kept = r.git(&["show", &format!("{commit}:{win}")]);
            for l in [
                "session: s",
                "started: 2026-12-31T23:20:46Z",
                "open_pr: o/r#7",
                "tags: x asked",
            ] {
                assert!(kept.lines().any(|k| k == l), "{tag} lost {l}: {kept}");
            }
            assert!(!kept.contains("status:"), "{tag} is open: {kept}");
        }
    }

    #[test]
    fn a_closed_item_two_hosts_reopened_to_one_state_is_still_a_decision() {
        let p = "queue/running/a.md";
        let (r, base) = reopened("ro4", p, p);
        assert_eq!(move_winner(&r.ctx(), "other", &base, "a.md", &[]), None);
    }

    #[test]
    fn a_move_back_toward_queued_is_still_a_decision() {
        let r = Repo::new("back");
        r.write("queue/review/a.md", &format!("slug: a\n---\n{LONG}"));
        let base = r.commit("base");
        r.git(&["checkout", "-qb", "other"]);
        r.mv("queue/review/a.md", "queue/queued/a.md");
        r.commit("other");
        r.git(&["checkout", "-q", "master"]);
        r.mv("queue/review/a.md", "queue/running/a.md");
        r.commit("head");
        assert_eq!(move_winner(&r.ctx(), "other", &base, "a.md", &[]), None);
    }

    #[test]
    fn a_close_against_an_open_move_settles_with_the_close_whole() {
        let (r, _) = forked(
            "sc",
            |r| {
                r.mv("queue/queued/a.md", "queue/running/a.md");
                r.write(
                    "queue/running/a.md",
                    &format!("slug: a\nstatus: \nsession: s\n---\n{LONG}"),
                );
            },
            |r| {
                r.mv("queue/queued/a.md", "queue/done/2026-12-30/a.md");
                r.write(
                    "queue/done/2026-12-30/a.md",
                    &format!("slug: a\nstatus: ok\n---\n{LONG}"),
                );
            },
        );
        let c = r.ctx();
        let out = r.merge_tree("other");
        let commit = settle_closes(&c, "other", &out, "merge").expect("settled");
        let files = r.git(&["ls-tree", "-r", "--name-only", &commit, "--", "queue/"]);
        assert_eq!(files, "queue/done/2026-12-30/a.md");
        assert_eq!(
            r.git(&["show", "-s", "--format=%s", &commit]),
            "merge, the close kept for a.md"
        );
        assert_eq!(settle_closes(&c, "other", "tree\nasks/x.md\n", "m"), None);
    }

    #[test]
    fn a_lease_conflict_keeps_the_winner_and_leaves_other_paths_listed() {
        let r = Repo::new("sl");
        r.write(".git/info/attributes", "shepherd/* merge=lease\n");
        r.write("shepherd/state", "base\n");
        r.write("notes.txt", "n\n");
        r.commit("base");
        r.git(&["checkout", "-qb", "other"]);
        std::fs::remove_file(r.0.join("shepherd/state")).unwrap();
        r.write("notes.txt", "theirs\n");
        r.commit("other");
        r.git(&["checkout", "-q", "master"]);
        r.write("shepherd/state", "ours\n");
        r.write("notes.txt", "ours\n");
        r.commit("head");
        let c = r.ctx();
        let out = r.merge_tree("other");
        let mine = settle_lease(&c, "other", &out, false).unwrap();
        assert_eq!(mine[1..], ["notes.txt".to_string()]);
        assert_eq!(
            r.git(&["show", &format!("{}:shepherd/state", mine[0])]),
            "ours"
        );
        let theirs = settle_lease(&c, "other", &out, true).unwrap();
        let ls = r.git(&["ls-tree", "-r", "--name-only", &theirs[0]]);
        assert!(!ls.contains("shepherd/state"), "{ls}");
        assert_eq!(settle_lease(&c, "other", "tree\nnotes.txt\n", false), None);
    }
}
