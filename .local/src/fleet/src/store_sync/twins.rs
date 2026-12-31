//! The queue twins and requeues of a merge: the copies of one item a clean or settled merge leaves in two places,
//! found ([`open_twins`], [`slug_twins`], [`moved_twins`]) and dropped from the merge commit ([`drop_twins`]), and
//! a requeue kept over the run it ended ([`requeued_runs`], [`keep_requeues`]). The engine's merge_settle makes the
//! merge commit (its lease and close rules) and hands it to [`settle`]; its settle_closes reads [`conflict_twins`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::{Command, Stdio};

use super::{lines_of, Ctx};
use crate::text::records;

/// What a merge left to fast-forward to after its twins and requeues (`None`: a requeue it could not keep, so no
/// merge), and the open copies it dropped, for record_kept_closes.
///
/// The merge commit of HEAD and `rf` the engine made (`merged`, of tree `base`), each with a later requeue kept over
/// the run it ended (keep_requeues), then less its twins. Twins go from a settled merge too: a close conflict in the
/// sync gap two hosts each added one slug in kept both copies, and agent-queue refused the slug, so dispatch never
/// started it (ar-8392).
pub fn settle(
    ctx: &Ctx,
    rf: &str,
    base: &str,
    merged: &str,
    msg: &str,
) -> (Option<String>, Vec<String>) {
    let (mut base, mut merged, mut msg) = (base.to_string(), merged.to_string(), msg.to_string());
    let mb = ctx
        .text(&["merge-base", "HEAD", rf], None)
        .unwrap_or_default();
    let runs = requeued_runs(ctx, &base, rf, &mb);
    if !runs.is_empty() {
        let names: Vec<&str> = runs.iter().map(|(_, n)| n.as_str()).collect();
        msg = format!("{msg}, a requeue kept: {}", names.join(" "));
        let kept = keep_requeues(ctx, &base, rf, &mb, &runs).and_then(|lt| {
            Some((
                ctx.text(
                    &["commit-tree", &lt, "-p", "HEAD", "-p", rf, "-m", &msg],
                    None,
                )?,
                lt,
            ))
        });
        match kept {
            Some((dt, lt)) if !dt.is_empty() => (base, merged) = (lt, dt),
            _ => {
                let all: Vec<String> = runs.iter().map(|(s, n)| format!("{s} {n}")).collect();
                ctx.log(true, &format!("ERROR: a merge could not keep a requeue over the run it ended ({}); not merged", all.join(" ")));
                return (None, Vec::new());
            }
        }
    }
    let moved: Vec<String> = moved_twins(ctx, &base, rf, &mb)
        .into_iter()
        .map(|(p, _, _)| p)
        .collect();
    let mut twins: BTreeSet<String> = open_twins(ctx, &base).into_iter().collect();
    twins.extend(slug_twins(ctx, &base, rf, &moved));
    twins.extend(moved);
    twins.remove("");
    if twins.is_empty() {
        return (Some(merged), Vec::new());
    }
    let twins: Vec<String> = twins.into_iter().collect();
    match drop_twins(ctx, rf, &base, &twins, &msg) {
        Some(dt) => (Some(dt), twins),
        None => {
            ctx.log(
                true,
                &format!(
                    "ERROR: a merge kept a queue twin it could not drop ({}); agent-queue refuses its slug until one copy goes",
                    twins.join(" ")
                ),
            );
            (Some(merged), Vec::new())
        }
    }
}

/// A queue path's state dir and file name: `queue/<state>/<name>.md`, or `queue/done/<day>/<name>.md` as
/// `done/<day>`.
fn parts(p: &str) -> Option<(String, &str)> {
    let rest = p.strip_prefix("queue/")?;
    let (dir, name) = rest.rsplit_once('/')?;
    let named = name.len() > 3 && name.ends_with(".md");
    let state = match dir.split_once('/') {
        None if matches!(dir, "queued" | "running" | "review") => dir.to_string(),
        Some(("done", day)) if !day.is_empty() && !day.contains('/') => format!("done/{day}"),
        _ => return None,
    };
    named.then_some((state, name))
}

/// An open path: `queue/(queued|running|review)/<name>.md`.
fn is_open(p: &str) -> bool {
    parts(p).is_some_and(|(s, _)| !s.starts_with("done/"))
}

/// The file name of a path.
fn base_name(p: &str) -> &str {
    p.rsplit_once('/').map_or(p, |(_, n)| n)
}

/// The slug of a stamped name (`<yyyymmdd-hhmmss>-<slug>.md`, agent-queue add's), from a path or a name.
fn stamped(p: &str) -> Option<&str> {
    let n = base_name(p).strip_suffix(".md")?;
    let b = n.as_bytes();
    let digits =
        |r: std::ops::Range<usize>| b.get(r).is_some_and(|d| d.iter().all(u8::is_ascii_digit));
    (b.len() > 16 && digits(0..8) && b[8] == b'-' && digits(9..15) && b[15] == b'-')
        .then(|| &n[16..])
}

/// The paths in `tree` of an item open (queued, running, review) that queue/done/ also holds. A close on one side
/// and a move on the other that git does not pair as renames (a short item, or one under 50% alike) merge clean as
/// two deletes and two adds, leaving both copies: the open one is a ghost agent-queue lists with no page (ar-3439
/// /code-review high, ar-4262).
fn open_twins(ctx: &Ctx, tree: &str) -> Vec<String> {
    let all = ctx.paths(tree, "queue");
    let closed: BTreeSet<&str> = all
        .iter()
        .filter(|p| parts(p).is_some_and(|(s, _)| s.starts_with("done/")))
        .map(|p| base_name(p))
        .collect();
    all.iter()
        .filter(|p| is_open(p) && closed.contains(base_name(p)))
        .cloned()
        .collect()
}

/// The paths in `tree` to drop of a queue item two hosts each added: one slug in two or more active files under
/// different names (agent-queue add names one `<yyyymmdd-hhmmss>-<slug>.md`), when neither HEAD nor `rf` held two
/// of them, so this merge made the twin. One copy stays: the one past queued (running or review) when there is
/// exactly one, else, all queued, the oldest name. Two copies past queued are two runs, left for a person: nothing
/// goes, and fleet-dispatch starved names it. The `skip` paths (moved_twins') are no copy: a re-add beside one is
/// the only active copy left. Each host's add refuses a slug its own queue holds, under its own lock, but the lock
/// is per host: two adds inside one sync gap both pass. Why: validate-ar-8107-225b6ad6 was added on razer-laptop at
/// 07:55:29 and on the workstation at 07:56:09 (2026-12-08); the merge kept both, and agent-queue refused every op
/// on it for 4h, so dispatch never started it (fix-queue-twin-item-write).
fn slug_twins(ctx: &Ctx, tree: &str, rf: &str, skip: &[String]) -> Vec<String> {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in ctx
        .paths(tree, "queue")
        .into_iter()
        .filter(|p| is_open(p) && !skip.contains(p))
    {
        let n = base_name(&p).strip_suffix(".md").unwrap_or_default();
        let key = stamped(&p).unwrap_or(n).to_string();
        by.entry(key).or_default().push(p);
    }
    let mut out = Vec::new();
    'slug: for mut paths in by.into_values() {
        if paths.len() < 2 {
            continue;
        }
        paths.sort();
        for side in ["HEAD", rf] {
            if paths
                .iter()
                .filter(|p| ctx.exists(&format!("{side}:{p}")))
                .count()
                > 1
            {
                continue 'slug;
            }
        }
        // The name only narrows it: every copy's header names the one slug.
        let mut slug = String::new();
        for p in &paths {
            let s = item_slug(ctx, &format!("{tree}:{p}"));
            if s.is_empty() || (!slug.is_empty() && slug != s) {
                continue 'slug;
            }
            slug = s;
        }
        let past: Vec<&String> = paths
            .iter()
            .filter(|p| !p.starts_with("queue/queued/"))
            .collect();
        if past.len() > 1 {
            continue;
        }
        let keep = past.first().copied().unwrap_or(&paths[0]).clone();
        for p in paths.into_iter().filter(|p| *p != keep) {
            ctx.log(
                false,
                &format!(
                    "merge: {slug} was added on both hosts; keeping {keep}, dropping its twin {p}"
                ),
            );
            out.push(p);
        }
    }
    out
}

/// `(twin path, side, kept path)` for each queued copy in `tree` that one side kept as slug_twins' oldest name,
/// dropping the base's queued copy of the slug, which the other side has since started or closed: the kept path is
/// that other copy, at that side. The twin goes and the moved copy stays, as slug_twins keeps the one past queued.
/// Paired by the base's path, not by the slug alone: a slug closed and added again later has no queued copy in the
/// base under the closed name, so the re-add stays. Why: cachyos kept 052757 of validate-dev-lane-steam-3d94993c and
/// dropped razer-laptop's 055506, which razer-laptop then ran to done; settle_closes matched copies by file name,
/// found none for 052757 on origin and refused the merge, so the store stopped (2026-12-22, ar-11323).
fn moved_twins(ctx: &Ctx, tree: &str, rf: &str, mb: &str) -> Vec<(String, String, String)> {
    if mb.is_empty() {
        return Vec::new();
    }
    let mut open: HashMap<String, Vec<String>> = HashMap::new();
    for p in queued(ctx, tree) {
        if let Some(s) = stamped(&p) {
            open.entry(s.to_string()).or_default().push(p);
        }
    }
    // A candidate: a queued copy in the base whose slug has another queued file in the tree.
    let cand: Vec<String> = queued(ctx, mb)
        .into_iter()
        .filter(|bp| {
            stamped(bp)
                .and_then(|s| open.get(s))
                .is_some_and(|o| !o.is_empty() && *o != [bp.clone()])
        })
        .collect();
    if cand.is_empty() {
        return Vec::new();
    }
    // Each rev's queue paths by file name, read once: a store holds thousands of closes.
    let (at_tree, at_head, at_ref) = (by_name(ctx, tree), by_name(ctx, "HEAD"), by_name(ctx, rf));
    let none = Vec::new();
    let mut out = Vec::new();
    for bp in &cand {
        let n = base_name(bp);
        // The tree still holding the base's copy is no drop.
        if at_tree.get(n).is_some_and(|v| v.contains(bp)) {
            continue;
        }
        let key = stamped(bp).unwrap_or_default();
        for (side, other, sn, on) in [
            ("HEAD", rf, &at_head, &at_ref),
            (rf, "HEAD", &at_ref, &at_head),
        ] {
            // <side> dropped the base's copy, and <other> moved its one copy past queued.
            let moved = match on.get(n).map(Vec::as_slice) {
                Some([w]) if !w.starts_with("queue/queued/") => w,
                _ => continue,
            };
            if sn.get(n).is_some_and(|v| !v.is_empty()) || !ctx.exists(&format!("{tree}:{moved}")) {
                continue;
            }
            out.extend(twins_of_move(
                ctx,
                (side, other, mb),
                moved,
                open.get(key).unwrap_or(&none),
            ));
        }
    }
    out
}

/// The queued copies at `rev` (none under a started or closed dir).
fn queued(ctx: &Ctx, rev: &str) -> Vec<String> {
    ctx.paths(rev, "queue/queued")
        .into_iter()
        .filter(|p| parts(p).is_some_and(|(s, _)| s == "queued"))
        .collect()
}

/// `rev`'s queue paths by file name.
fn by_name(ctx: &Ctx, rev: &str) -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for p in ctx
        .paths(rev, "queue")
        .into_iter()
        .filter(|p| parts(p).is_some())
    {
        m.entry(base_name(&p).to_string()).or_default().push(p);
    }
    m
}

/// moved_twins' lines for one move: each open copy of the slug that `side` alone added, of the item `other` moved
/// to `moved`.
fn twins_of_move(
    ctx: &Ctx,
    (side, other, mb): (&str, &str, &str),
    moved: &str,
    open: &[String],
) -> Vec<(String, String, String)> {
    let s = item_slug(ctx, &format!("{other}:{moved}"));
    if s.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for p in open {
        if !ctx.exists(&format!("{side}:{p}"))
            || ctx.exists(&format!("{other}:{p}"))
            || ctx.exists(&format!("{mb}:{p}"))
            || item_slug(ctx, &format!("{side}:{p}")) != s
        {
            continue;
        }
        ctx.log(
            false,
            &format!("merge: {s} was added on both hosts and {other} moved the copy {side} dropped; keeping {moved}, dropping its twin {p}"),
        );
        out.push((p.clone(), other.to_string(), moved.to_string()));
    }
    out
}

/// moved_twins' lines whose twin is among the conflict `paths`, for settle_closes, which drops each twin and keeps
/// its moved copy whole. Nothing on a criss-cross merge base.
pub fn conflict_twins(ctx: &Ctx, rf: &str, tree: &str, paths: &[String]) -> Vec<String> {
    let Some(mb) = ctx.text(&["merge-base", "--all", "HEAD", rf], None) else {
        return Vec::new();
    };
    if mb.is_empty() || mb.contains('\n') {
        return Vec::new();
    }
    moved_twins(ctx, tree, rf, &mb)
        .into_iter()
        .filter(|(p, _, _)| paths.contains(p))
        .map(|(p, side, at)| format!("{p} {side} {at}"))
        .collect()
}

/// The `slug:` of a queue item's header at `<rev>:<path>`; empty when there is none.
fn item_slug(ctx: &Ctx, spec: &str) -> String {
    let text = String::from_utf8_lossy(&ctx.cat(spec).unwrap_or_default()).into_owned();
    for (i, l) in records(&text).enumerate() {
        if l == "---" && i > 0 {
            break;
        }
        if let Some(v) = l.strip_prefix("slug:") {
            return v
                .trim_start_matches(' ')
                .trim_end_matches([' ', '\t', '\r'])
                .to_string();
        }
    }
    String::new()
}

/// The merge commit of HEAD and `rf` with `tree` less the `twins` paths: the close or the kept copy wins, as
/// settle_closes keeps a close on a conflict.
fn drop_twins(ctx: &Ctx, rf: &str, tree: &str, twins: &[String], msg: &str) -> Option<String> {
    let idx = ctx.scratch()?;
    let idx_file = idx.join("index");
    let i = Some(idx_file.as_path());
    ctx.run(&["read-tree", tree], i)?;
    let mut rm = vec!["update-index", "--force-remove", "--"];
    rm.extend(twins.iter().map(String::as_str));
    ctx.run(&rm, i)?;
    let t = ctx.text(&["write-tree"], i)?;
    let names: Vec<&str> = twins.iter().map(|p| base_name(p)).collect();
    let m = format!("{msg}, a twin dropped: {}", names.join(" "));
    ctx.text(&["commit-tree", &t, "-p", "HEAD", "-p", rf, "-m", &m], None)
        .filter(|c| !c.is_empty())
}

/// `(side, file name)` for each item `tree` holds in running/ that one side (HEAD or `rf`) requeued after the other
/// side's run started: its queued copy's `requeued:` is later than that running copy's `started:` (both
/// agent-queue's fixed-width UTC, so the strings sort by time). The requeue ended that run. A start after a requeue
/// has the later stamp, so it stays. So does a run resumed since the base held the item in review: a resume keeps
/// its first `started:`, and the requeue was of the item in review, not of that run.
fn requeued_runs(ctx: &Ctx, tree: &str, rf: &str, mb: &str) -> Vec<(String, String)> {
    let running = item_names(ctx, tree, "running");
    let mut out = Vec::new();
    for (side, other) in [("HEAD", rf), (rf, "HEAD")] {
        let queued = item_names(ctx, side, "queued");
        for n in running.intersection(&queued) {
            let at = item_stamp(ctx, &format!("{side}:queue/queued/{n}"), "requeued");
            let st = item_stamp(ctx, &format!("{other}:queue/running/{n}"), "started");
            if at.is_empty() || st.is_empty() || at <= st {
                continue;
            }
            if mb.is_empty() || !ctx.exists(&format!("{mb}:queue/review/{n}")) {
                out.push((side.to_string(), n.clone()));
            }
        }
    }
    out
}

/// The queue file names `rev` holds in that open state.
fn item_names(ctx: &Ctx, rev: &str, state: &str) -> BTreeSet<String> {
    let pre = format!("queue/{state}/");
    ctx.paths(rev, &format!("queue/{state}"))
        .into_iter()
        .filter_map(|p| {
            p.strip_prefix(&pre)
                .filter(|n| !n.contains('/') && n.ends_with(".md"))
                .map(str::to_string)
        })
        .collect()
}

/// The header's UTC stamp (`YYYY-MM-DDTHH:MM:SSZ`) under `key` at `<rev>:<path>`; empty when the file, the key or
/// the form is missing.
fn item_stamp(ctx: &Ctx, spec: &str, key: &str) -> String {
    let text = String::from_utf8_lossy(&ctx.cat(spec).unwrap_or_default()).into_owned();
    let pre = format!("{key}:");
    let mut out = Vec::new();
    for l in records(&text).take_while(|l| *l != "---") {
        let Some(v) = l.strip_prefix(pre.as_str()) else {
            continue;
        };
        let v = v.trim_start_matches(' ').trim_end_matches(' ');
        if utc_stamp(v) {
            out.push(v);
        }
    }
    out.join("\n")
}

/// `YYYY-MM-DDTHH:MM:SSZ`, digit by digit.
fn utc_stamp(v: &str) -> bool {
    let shape = b"dddd-dd-ddTdd:dd:ddZ";
    v.len() == shape.len()
        && v.bytes().zip(shape).all(|(c, &s)| {
            if s == b'd' {
                c.is_ascii_digit()
            } else {
                c == s
            }
        })
}

/// Lines from the first `---` on, as `sed -n '/^---$/,$p'` prints them.
fn from_body(b: &[u8]) -> Vec<u8> {
    let mut at = 0;
    for l in b.split_inclusive(|c| *c == b'\n') {
        if l.strip_suffix(b"\n").unwrap_or(l) == b"---" {
            return b[at..].to_vec();
        }
        at += l.len();
    }
    Vec::new()
}

/// The blob of the requeued copy (`q`, a `<rev>:<path>`) with what the run it ended (`r`) had recorded on its own
/// copy (open_pr:, sessions:, a comment): the two merged by merge-item, where the requeue wins a key both set, less
/// the headers a requeue drops. With no copy in the base, the body lines both hold are the base. Bodies that
/// conflict keep the queued one, and merge-item saves the running copy under lost/.
fn requeued_item(ctx: &Ctx, q: &str, r: &str, mb: &str, n: &str) -> Option<String> {
    let d = ctx.scratch()?;
    let (q, r) = (ctx.cat(q)?, ctx.cat(r)?);
    let mut b = Vec::new();
    for st in ["queued", "running"] {
        if !mb.is_empty() && b.is_empty() {
            b = ctx.cat(&format!("{mb}:queue/{st}/{n}")).unwrap_or_default();
        }
    }
    let f = |name: &str| d.join(name);
    let write = |name: &str, data: &[u8]| std::fs::write(f(name), data).ok();
    if b.is_empty() {
        write("qb", &from_body(&q))?;
        write("rb", &from_body(&r))?;
        let mut c = Command::new("diff");
        c.args([
            "--old-line-format=",
            "--new-line-format=",
            "--unchanged-line-format=%L",
        ])
        .arg(f("qb"))
        .arg(f("rb"))
        .stdin(Stdio::null())
        .stderr(Stdio::null());
        b = fleet_base::output(&mut c).ok()?.stdout;
    }
    write("q", &q)?;
    write("r", &r)?;
    write("b", &b)?;
    write("out", &q)?;
    // merge-item's answer is the engine's to log, not this verb's stdout.
    let mut c = Command::new(&ctx.bin);
    c.arg("merge-item")
        .arg(f("b"))
        .arg(f("out"))
        .arg(f("r"))
        .arg(format!("queue/queued/{n}"));
    c.stdin(Stdio::null())
        .stdout(Stdio::from(std::io::stderr()));
    if !fleet_base::status(&mut c).ok()?.success() {
        return None;
    }
    let out = std::fs::read(f("out")).ok()?;
    write("kept", &drop_headers(&q, &out))?;
    let kept = f("kept");
    ctx.text(&["hash-object", "-w", "--", &kept.to_string_lossy()], None)
        .filter(|h| !h.is_empty())
}

/// `out`'s lines less each header (before the first `---`) a requeue drops that `q`'s header does not hold.
fn drop_headers(q: &[u8], out: &[u8]) -> Vec<u8> {
    let key = |l: &[u8]| {
        l.iter()
            .position(|c| *c == b':')
            .map_or(Vec::new(), |i| l[..i].to_vec())
    };
    let lines = |b: &[u8]| -> Vec<Vec<u8>> {
        let t = b.strip_suffix(b"\n").unwrap_or(b);
        if b.is_empty() {
            return Vec::new();
        }
        t.split(|c| *c == b'\n').map(<[u8]>::to_vec).collect()
    };
    let own: BTreeSet<Vec<u8>> = lines(q)
        .into_iter()
        .take_while(|l| l != b"---")
        .map(|l| key(&l))
        .filter(|k| !k.is_empty())
        .collect();
    let drops: BTreeSet<&[u8]> = crate::requeue::REQUEUE_DROPS
        .iter()
        .map(|k| k.as_bytes())
        .collect();
    let mut body = false;
    let mut kept = Vec::new();
    for l in lines(out) {
        if l == b"---" {
            body = true;
        }
        let k = key(&l);
        if body || !drops.contains(k.as_slice()) || own.contains(&k) {
            kept.push(l);
        }
    }
    let mut v = Vec::new();
    for l in kept {
        v.extend_from_slice(&l);
        v.push(b'\n');
    }
    v
}

/// `tree` with each of the `runs` items back in queued/ (requeued_item) and its running copy gone. Why: oomd killed
/// ar-11240's run on hp-victus, razer-laptop requeued it, and hp-victus, which had never synced the item, kept its
/// own running copy as the one past queued. The item then sat in running/ with no session, so nothing could start
/// or settle it (2026-12-22, ar-11302).
fn keep_requeues(
    ctx: &Ctx,
    tree: &str,
    rf: &str,
    mb: &str,
    runs: &[(String, String)],
) -> Option<String> {
    let idx = ctx.scratch()?;
    let idx_file = idx.join("index");
    let i = Some(idx_file.as_path());
    ctx.run(&["read-tree", tree], i)?;
    for (side, n) in runs {
        let other = if side == "HEAD" { rf } else { "HEAD" };
        let ok = requeued_item(
            ctx,
            &format!("{side}:queue/queued/{n}"),
            &format!("{other}:queue/running/{n}"),
            mb,
            n,
        )
        .and_then(|blob| {
            ctx.run(
                &[
                    "update-index",
                    "--force-remove",
                    "--",
                    &format!("queue/running/{n}"),
                ],
                i,
            )?;
            ctx.run(
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("100644,{blob},queue/queued/{n}"),
                ],
                i,
            )
        })
        .is_some();
        ctx.log(false, &format!("merge: {n} was requeued after its run started; keeping the queued copy over the running one"));
        if !ok {
            return None;
        }
    }
    ctx.text(&["write-tree"], i).filter(|t| !t.is_empty())
}

/// The answer lines of `settle`: the merge to fast-forward to (empty for none), then each dropped copy.
pub fn settle_lines(merged: Option<String>, dropped: Vec<String>) -> Vec<u8> {
    let mut all = vec![merged.unwrap_or_default()];
    all.extend(dropped);
    lines_of(&all.iter().map(String::as_str).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_paths_parse_by_state_and_name() {
        assert_eq!(parts("queue/queued/a.md"), Some(("queued".into(), "a.md")));
        assert_eq!(
            parts("queue/done/2026-12-22/a.md"),
            Some(("done/2026-12-22".into(), "a.md"))
        );
        assert_eq!(parts("queue/done/a.md"), None);
        assert_eq!(parts("queue/queued/.md"), None);
        assert_eq!(parts("queue/queued/x/a.md"), None);
        assert_eq!(parts("queue/parked/a.md"), None);
    }

    #[test]
    fn a_stamped_name_gives_its_slug() {
        assert_eq!(
            stamped("queue/queued/20261222-052757-validate-x.md"),
            Some("validate-x")
        );
        assert_eq!(stamped("queue/queued/validate-x.md"), None);
        assert_eq!(stamped("20261222-05275-x.md"), None);
    }

    #[test]
    fn a_stamp_is_fixed_width_utc() {
        assert!(utc_stamp("2026-12-22T05:27:57Z"));
        assert!(!utc_stamp("2026-12-22T05:27:57-0800"));
    }

    #[test]
    fn the_body_starts_at_the_first_rule() {
        assert_eq!(from_body(b"a: 1\n---\nbody\n"), b"---\nbody\n");
        assert_eq!(from_body(b"a: 1\n"), b"");
    }

    #[test]
    fn a_requeue_drops_the_run_headers_the_queued_copy_lacks() {
        let q = b"slug: x\nrequeued: 2026-12-22T05:00:00Z\nhost: a\n---\nbody\n";
        let out = b"slug: x\nrequeued: 2026-12-22T05:00:00Z\nhost: a\nsession: s\nopen_pr: 4\n---\nsession: in body\n";
        assert_eq!(
            drop_headers(q, out),
            b"slug: x\nrequeued: 2026-12-22T05:00:00Z\nhost: a\nopen_pr: 4\n---\nsession: in body\n".to_vec()
        );
    }

    #[test]
    fn the_answer_is_the_merge_then_the_drops() {
        assert_eq!(settle_lines(Some("c".into()), vec!["p".into()]), b"c\np\n");
        assert_eq!(settle_lines(None, vec![]), b"\n");
    }
}
