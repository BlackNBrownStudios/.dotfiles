//! The queue's read verbs that run native: `mine`, `ask-holds`, `after-open` and `lock-miss` (`human-work` is humanwork.rs). Each refusal says
//! what the bash verb said (`agent-queue: <why>` on stderr, exit 1); a lock that stays busy exits 75.
//! `list`, `next` and `show` are lists.rs, `stats` is stats.rs, and `mix`, `admission`, `overlaps` and `owner-check` are tallies.rs.

use super::add::{self, Setting};
use super::addops::die;
use super::hold::Eval;
use super::moveverbs::world;
use super::setverbs::find;
use super::{board, cli, gatetag, store};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

/// The queue's settings as the bash entry sets them, else the exit of the refusal it printed.
pub(super) fn setting() -> Result<Setting, i32> {
    add::settings().map_err(die)
}

/// `read` under the shared queue lock, as lock_read took it; `Err` is the exit when it cannot be had.
pub(super) fn locked<T>(s: &Setting, read: impl FnOnce() -> T) -> Result<T, i32> {
    let c = add::call("read", &add::world_args(s), vec![]).map_err(die)?;
    match cli::read_shared(&c, &s.dir, read) {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(rc)) => Err(rc),
        Err(e) => Err(die(e)),
    }
}

/// The lines on stdout, or kept for hub-core when the verb runs in its process (hub.rs). A kept
/// read takes no stdout lock: a caller that holds it while waiting on the read would never return.
pub(super) fn print(lines: &[String]) {
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    crate::stream::out_text(&text);
}

/// `agent-queue lock-miss [--hours H] [--max N]`: the store core's report over this queue's miss log.
pub fn lock_miss(args: &[String]) -> i32 {
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let mut argv = vec![
        "lock-miss".to_string(),
        "--log".into(),
        s.dir.join("lock-miss.jsonl").to_string_lossy().into_owned(),
    ];
    argv.extend_from_slice(args);
    cli::run(&argv)
}

/// ask-holds' line for each ask/ tag of an open board row: `<row id>\t<ask id>\t<options>`, the
/// options `+`-joined as the tag `/`-joins them. Only rows asked of `id` count, any when it is empty.
fn row_holds(b: &board::Board, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    for r in b.rows.iter().filter(|r| r.open()) {
        for t in &r.tags {
            let Some(rest) = t.strip_prefix("ask/") else {
                continue;
            };
            let parts: Vec<&str> = rest.split('/').collect();
            if id.is_empty() || parts[0] == id {
                let rid = r.id.as_deref().unwrap_or("");
                out.push(format!("{rid}\t{}\t{}", parts[0], parts[1..].join("+")));
            }
        }
    }
    out
}

/// ask-holds' line for each ask gate of an item (either spelling): `<slug>\t<ask id>\t<options>`,
/// the options `+`-joined as the colon spelling writes them after its `=`.
fn item_holds(slug: &str, tags: &str, id: &str) -> Vec<String> {
    tags.split_whitespace()
        .filter_map(gatetag::ask_spec)
        .filter_map(|rest| {
            let mut a = rest.split('=');
            let ask = a.next().unwrap_or("");
            (id.is_empty() || ask == id)
                .then(|| format!("{slug}\t{ask}\t{}", a.next().unwrap_or("")))
        })
        .collect()
}

/// ask-holds' line for an item whose `merge_ask: <id> <head>` names an ask (dispatch's approval ask for
/// its PR, mergeask.rs): `<slug>\t<ask id>\t\tmerge_ask`. The item carries that ask's answer (dispatch
/// reads the approve from the ask) without being held on it, so the fourth column keeps it apart.
fn item_carries(slug: &str, merge_ask: &str, id: &str) -> Option<String> {
    let ask = merge_ask.split_whitespace().next()?;
    (id.is_empty() || ask == id).then(|| format!("{slug}\t{ask}\t\tmerge_ask"))
}

/// `agent-queue ask-holds [<id>]`: each open board row gated #ask/<id>[/<option>...] and each active
/// item tagged ask:<id>[=<option>[+<option>]], from the header's slug and tags lines alone, then each
/// active item carrying a merge ask (item_carries). Why:
/// agent-ask asks this on every card and answer, and `list --json` built every item's whole record for
/// it, 1.7 s against a few ms (2026-11-13). A board that cannot be read lists the items alone.
pub fn ask_holds(args: &[String]) -> i32 {
    let id = args.first().map_or("", String::as_str);
    if let Some(b) = board::read(board::NOTES, "", &[]) {
        print(&row_holds(&b, id));
    }
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let lines = locked(&s, || {
        let mut out = Vec::new();
        for state in store::ACTIVE.iter().rev() {
            for f in store::items_in(&s.dir.join(state)) {
                let slug = store::field(&f, "slug");
                if !slug.is_empty() {
                    out.extend(item_holds(&slug, &store::field(&f, "tags"), id));
                    out.extend(item_carries(&slug, &store::field(&f, "merge_ask"), id));
                }
            }
        }
        out
    });
    match lines {
        Ok(l) => {
            print(&l);
            0
        }
        Err(rc) => rc,
    }
}

/// `agent-queue after-open <slug>`: the first item or board row the item waits after that is not finished, as its
/// hold reads it (Eval::first_open); exit 1, printing nothing, when none is.
pub fn after_open(args: &[String]) -> i32 {
    let [slug] = args else {
        return die("after-open needs one slug");
    };
    let open = || -> Result<Option<String>, i32> {
        let s = setting()?;
        let w = world(&s)?;
        locked(&s, || {
            let f = find(&s, slug, false)?;
            Ok(f.and_then(|f| Eval::new(&w).first_open(&store::field(&f, "after"))))
        })?
    };
    match open() {
        Ok(Some(on)) => {
            print(&[on]);
            0
        }
        Ok(None) => 1,
        Err(rc) => rc,
    }
}

/// An active item as mine reads it.
struct Mine {
    slug: String,
    file: PathBuf,
    running: bool,
    session: String,
    sessions: String,
}

/// The running and review items, each state oldest first.
fn mine_items(s: &Setting) -> Result<Vec<Mine>, i32> {
    locked(s, || {
        let mut out = Vec::new();
        for state in ["running", "review"] {
            for f in store::items_in(&s.dir.join(state)) {
                let slug = store::field(&f, "slug");
                if slug.is_empty() {
                    continue;
                }
                out.push(Mine {
                    slug,
                    running: state == "running",
                    session: store::field(&f, "session"),
                    sessions: store::field(&f, "sessions"),
                    file: f,
                });
            }
        }
        out
    })
}

/// The caller's own session as an item records it, `<tmux server>:<session>` (core.sh own_session).
pub(super) fn own_session() -> Option<String> {
    let tmux = std::env::var("TMUX").ok().filter(|t| !t.is_empty())?;
    let out = fleet_base::output(
        Command::new("tmux")
            .args(["display-message", "-p", "#{session_name}"])
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    let name = String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string();
    if name.is_empty() {
        return None;
    }
    let socket = tmux.split(',').next().unwrap_or("");
    let server = Path::new(socket)
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
    Some(format!("{server}:{name}"))
}

/// mine's flags: `--session s`, `--sid id` (that Claude session alone), `--newest`.
#[derive(Default)]
struct MineArgs {
    session: String,
    sid: String,
    only: bool,
    newest: bool,
}

fn mine_args(args: &[String]) -> Result<MineArgs, String> {
    let mut o = MineArgs::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--session" | "--sid" => {
                let v = it
                    .next()
                    .filter(|v| !v.is_empty())
                    .ok_or(format!("{a} needs a value"))?;
                if a == "--session" {
                    o.session = v.clone();
                } else {
                    (o.sid, o.only) = (v.clone(), true);
                }
            }
            "--newest" => o.newest = true,
            _ => return Err("usage: agent-queue mine [--session s | --sid id] [--newest]".into()),
        }
    }
    Ok(o)
}

/// --newest (a resume): a running item before a review one, whose header a PR poller may rewrite;
/// among those, the one updated last, since every header write rewrites its file.
fn newest<'a>(mine: &[&'a Mine]) -> Option<&'a Mine> {
    let running: Vec<&Mine> = mine.iter().copied().filter(|m| m.running).collect();
    let pool = if running.is_empty() {
        mine.to_vec()
    } else {
        running
    };
    let mtime = |m: &Mine| {
        std::fs::metadata(&m.file)
            .and_then(|d| d.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH)
    };
    pool.into_iter()
        .max_by(|a, b| (mtime(a), &a.file).cmp(&(mtime(b), &b.file)))
}

/// `agent-queue mine [--session s | --sid id] [--newest]`: the item this session is working, so
/// agent-land can close it with no slug: exit 1 when none, 2 when more than one (pass the slug). The
/// Claude session id decides first: an item lists every session that worked it (`sessions:`), whatever
/// window it ran in. Without one, the tmux session, and only a running item: a hub session hosts many
/// conversations, and a review item of an earlier one is not this one's (2026-11-05 a land closed
/// c1103's parked item that way). --sid asks of that Claude session alone, with no tmux fallback.
pub fn mine(args: &[String]) -> i32 {
    let o = match mine_args(args) {
        Ok(o) => o,
        Err(e) => return die(e),
    };
    let s = match setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let sid = if o.only {
        o.sid.clone()
    } else {
        fleet_base::var("CLAUDE_CODE_SESSION_ID")
    };
    match mine_pick(&s, &o, &sid) {
        Ok(slug) => {
            print(&[slug]);
            0
        }
        Err(rc) => rc,
    }
}

/// mine's answer, else its exit. One read answers both asks, so they see the queue at one moment.
fn mine_pick(s: &Setting, o: &MineArgs, sid: &str) -> Result<String, i32> {
    let mut items: Option<Vec<Mine>> = None;
    let mut pick: Vec<usize> = Vec::new();
    if o.session.is_empty() && !sid.is_empty() {
        let it = mine_items(s)?;
        pick = (0..it.len())
            .filter(|&i| it[i].sessions.split(' ').any(|x| x == sid))
            .collect();
        items = Some(it);
    }
    if o.only && pick.is_empty() {
        return Err(cli::EX_NO);
    }
    if pick.is_empty() {
        let session = if o.session.is_empty() {
            match own_session() {
                Some(x) => x,
                None if !sid.is_empty() => return Err(cli::EX_NO),
                None => return Err(die("not in tmux: pass --session <server>:<session>")),
            }
        } else {
            o.session.clone()
        };
        if items.is_none() {
            items = Some(mine_items(s)?);
        }
        let it = items.as_deref().unwrap_or_default();
        pick = (0..it.len())
            .filter(|&i| it[i].running && it[i].session == session)
            .collect();
    }
    let it = items.unwrap_or_default();
    let found: Vec<&Mine> = pick.iter().map(|&i| &it[i]).collect();
    match found.as_slice() {
        [] => Err(cli::EX_NO),
        [one] => Ok(one.slug.clone()),
        _ if !o.newest => {
            let names: String = found.iter().map(|m| format!("{} ", m.slug)).collect();
            super::addops::note(format!("more than one item is this session's: {names}"));
            Err(2)
        }
        _ => newest(&found)
            .map(|m| m.slug.clone())
            .ok_or_else(|| die("could not read the queue")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_holds_read_open_rows_ask_tags() {
        let b = board::parse(
            r#"{"rows":[{"id":"a-1","state":"open","tags_cased":["ask/KxL6vp/keep/drop","x"]},
            {"id":"a-2","state":"done","tags":["ask/KxL6vp"]},
            {"id":"a-3","state":"doing","tags":["ask/other"]}]}"#,
        )
        .unwrap();
        assert_eq!(
            row_holds(&b, ""),
            ["a-1\tKxL6vp\tkeep+drop", "a-3\tother\t"]
        );
        assert_eq!(row_holds(&b, "KxL6vp"), ["a-1\tKxL6vp\tkeep+drop"]);
        assert!(row_holds(&b, "nope").is_empty());
    }

    #[test]
    fn item_carries_reads_the_merge_ask_id_alone() {
        assert_eq!(
            item_carries("s", "lJByYs 4324825", "").as_deref(),
            Some("s\tlJByYs\t\tmerge_ask")
        );
        assert!(item_carries("s", "lJByYs 4324825", "lJByYs").is_some());
        // NEGATIVE CONTROL: another ask's id, or no merge ask, carries nothing.
        assert!(item_carries("s", "lJByYs 4324825", "other").is_none());
        assert!(item_carries("s", "", "").is_none());
    }

    #[test]
    fn item_holds_read_ask_tags() {
        let tags = "x ask:A1=yes+no ask:B2 #ask/C3";
        assert_eq!(item_holds("s", tags, ""), ["s\tA1\tyes+no", "s\tB2\t"]);
        assert_eq!(item_holds("s", tags, "B2"), ["s\tB2\t"]);
        assert!(item_holds("s", tags, "C3").is_empty());
    }

    #[test]
    fn mine_args_take_the_flags() {
        let a = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        let o = mine_args(&a("--sid x --newest")).unwrap();
        assert!(o.only && o.newest && o.sid == "x");
        assert_eq!(mine_args(&a("--session lab:s")).unwrap().session, "lab:s");
        assert!(mine_args(&a("--session")).is_err());
        assert!(mine_args(&a("--bogus")).is_err());
    }

    #[test]
    fn newest_prefers_running() {
        let m = |slug: &str, running: bool| Mine {
            slug: slug.into(),
            file: PathBuf::from(format!("/nonexistent/{slug}")),
            running,
            session: String::new(),
            sessions: String::new(),
        };
        let (a, b, c) = (m("a", false), m("b", true), m("c", false));
        assert_eq!(newest(&[&a, &b, &c]).unwrap().slug, "b");
        assert_eq!(newest(&[&a, &c]).unwrap().slug, "c");
    }

    #[test]
    fn a_session_finds_its_own_item_by_its_id_or_its_tmux_session() {
        let s = fleet_base::test_util::Scratch::new("reads-mine");
        let set = Setting::with_tools(s.0.join("q"), s.0.join("bin"));
        let item = |state: &str, slug: &str, head: &str| {
            fleet_base::test_util::write(
                &s.0.join(format!("q/{state}/1-{slug}.md")),
                &format!("slug: {slug}\n{head}---\nbrief\n"),
            );
        };
        item("running", "a", "session: lab:s\nsessions: c0 c1\n");
        item("review", "b", "session: lab:r\nsessions: c2\n");
        let only = |sid: &str| {
            let o = MineArgs {
                only: true,
                ..MineArgs::default()
            };
            mine_pick(&set, &o, sid)
        };
        assert_eq!(only("c1").as_deref(), Ok("a"));
        assert_eq!(only("c2").as_deref(), Ok("b"));
        assert_eq!(only("c9"), Err(cli::EX_NO));
        let at = |session: &str| {
            let o = MineArgs {
                session: session.into(),
                ..MineArgs::default()
            };
            mine_pick(&set, &o, "")
        };
        assert_eq!(at("lab:s").as_deref(), Ok("a"));
        assert_eq!(
            at("lab:r"),
            Err(cli::EX_NO),
            "in review, so its session is done"
        );
        item("running", "a2", "session: lab:s\nsessions: c1\n");
        assert_eq!(only("c1"), Err(2), "two items say they are this session's");
    }
}
