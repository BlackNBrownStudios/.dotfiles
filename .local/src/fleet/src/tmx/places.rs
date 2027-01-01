//! Where each terminal has been. Prefix+L is the last PLACE, a session and window on any world,
//! which tmux's per-server, per-session `switch-client -l` cannot answer. The .tmux.conf hooks call
//! `mark` on every arrival, keyed by tty (which survives a hop while the client does not); `back`
//! (in land.rs) goes to the place before. Each visit is also seen, so `recent` can reopen a session
//! closed in the last week where it was.

use super::{die, land, tm, worlds};
use agent_core::files::{flock_within, replace, report_write, Mode};
use std::path::PathBuf;

/// How long a mark waits on the places lock: the holder runs one list-clients, so past this a
/// server is wedged and the mark fails loudly rather than queue every later hook behind it.
const MARK_LOCK_SECS: u64 = 5; // mechanism: one list-clients holds it
/// How long a closed session stays reopenable.
const RECENT_DAYS: i64 = 7; // mechanism: the window recent promises in its usage

fn place_file(tty: &str) -> PathBuf {
    tm::state("places").join(tty.replace('/', "_"))
}

/// The place `tty` was before its current one: (server, session, window).
pub fn before(tty: &str) -> Option<(String, String, String)> {
    let text = std::fs::read_to_string(place_file(tty)).ok()?;
    let line = text.lines().nth(1)?;
    let mut f = line.splitn(3, '\t').map(str::to_string);
    Some((
        f.next()?,
        f.next().unwrap_or_default(),
        f.next().unwrap_or_default(),
    ))
}

/// The file holds "now" then "before"; the caller holds the lock.
fn mark_one(tty: &str, here: &str) -> bool {
    let f = place_file(tty);
    let Some(text) = fleet_store::store::read_or_set_aside(&f) else {
        return false;
    };
    let now = text.lines().next().unwrap_or("");
    now == here || replace(&f, format!("{here}\n{now}\n")).is_ok()
}

/// mark <socket_path> <session> <window_id> [<tty>]: this terminal is now here; with no tty
/// (session-window-changed has no client), every terminal on that session. Hooks fire several
/// marks per arrival, on two servers at once for a hop, so each reads and rewrites under one lock,
/// and records only a client list-clients shows on that window now: a hook that ran late, after
/// the client moved on, would otherwise make the place it left "now".
pub fn mark(args: &[String]) -> i32 {
    let get = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let (sock, sess, win, tty) = (get(0), get(1), get(2), get(3));
    if sock.is_empty() || sess.is_empty() || win.is_empty() {
        return 0;
    }
    let srv = agent_core::names::basename(sock);
    let dir = tm::state("places");
    if std::fs::create_dir_all(&dir).is_err() {
        return 0;
    }
    let Ok(lock) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(".lock"))
    else {
        return 0;
    };
    let Ok(Some(_held)) = flock_within(lock, Mode::Exclusive, MARK_LOCK_SECS) else {
        return 1;
    };
    let here = format!("{srv}\t{sess}\t{win}");
    let mut arrived = false;
    for l in tm::out(
        srv,
        &[
            "list-clients",
            "-t",
            &format!("={sess}"),
            "-F",
            "#{client_tty}\t#{window_id}",
        ],
    )
    .lines()
    {
        let (t, w) = l.split_once('\t').unwrap_or((l, ""));
        if !t.is_empty() && w == win && (tty.is_empty() || t == tty) {
            arrived = true;
            mark_one(t, &here);
        }
    }
    if arrived {
        seen(srv, sess);
    }
    0
}

/// `srv__<sess, percent-encoded>`: one record per session, any name a tmux session may carry.
fn seen_file(srv: &str, sess: &str) -> PathBuf {
    let enc: String = sess
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"._-".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    tm::state("sessions").join(format!("{srv}__{enc}"))
}

/// Record a visit: when, and the directory the session started in, for a reopen.
fn seen(srv: &str, sess: &str) {
    let dir = tm::out(
        srv,
        &[
            "display-message",
            "-p",
            "-t",
            &format!("={sess}:"),
            "#{session_path}",
        ],
    );
    let dir = dir.trim_end_matches('\n');
    if dir.is_empty() || std::fs::create_dir_all(tm::state("sessions")).is_err() {
        return;
    }
    let now = fleet_base::clock::now_f64() as i64;
    let seen = seen_file(srv, sess);
    report_write(
        &seen,
        replace(&seen, format!("{now}\t{srv}\t{sess}\t{dir}\n")),
    );
}

/// (epoch, server, session, dir) of each session seen and closed since, newest first. A record past
/// the window is deleted; one whose directory is gone or whose world is hidden is skipped.
fn closed() -> Vec<Closed> {
    let cut = fleet_base::clock::now_f64() as i64 - RECENT_DAYS * 86400;
    let mut v = Vec::new();
    for e in std::fs::read_dir(tm::state("sessions"))
        .into_iter()
        .flatten()
        .flatten()
    {
        // A dot name is a record being written (files::replace's temp), not one yet.
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || !name.contains("__") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(e.path()) else {
            continue;
        };
        let f: Vec<&str> = text.lines().next().unwrap_or("").splitn(4, '\t').collect();
        let [t, srv, sess, dir] = f[..] else { continue };
        let Ok(t) = t.parse::<i64>() else { continue };
        if srv.is_empty() || sess.is_empty() || tm::has(srv, sess) {
            continue;
        }
        if t < cut {
            let _ = std::fs::remove_file(e.path());
            continue;
        }
        if std::path::Path::new(dir).is_dir() && !worlds::hidden(srv) {
            v.push((t, srv.to_string(), sess.to_string(), dir.to_string()));
        }
    }
    v.sort_by_key(|a| std::cmp::Reverse(a.0));
    v
}

fn display(r: &Closed) -> String {
    let dir = agent_core::paths::tilde_in(
        std::path::Path::new(&fleet_base::var("HOME")),
        std::path::Path::new(&r.3),
    );
    format!(
        "{:<4} {}/{}  {dir}",
        agent_core::fmt::idle_min((fleet_base::clock::now_f64() as i64 - r.0) / 60),
        r.1,
        r.2
    )
}

type Closed = (i64, String, String, String);

/// The closed session chosen in fzf; None on a cancel or an empty list, Err the exit code.
fn picked(rows: &[Closed]) -> Result<Option<Closed>, i32> {
    if rows.is_empty() {
        println!("tmx: no session closed in the last {RECENT_DAYS} days");
        return Ok(None);
    }
    if !tm::has_program("fzf") {
        return Err(die(
            "fzf not installed (tmx recent --list works without it)",
        ));
    }
    let input: String = rows
        .iter()
        .enumerate()
        .map(|(i, r)| format!("{i}\t{}\n", display(r)))
        .collect();
    let mut c = tm::fzf(
        "2",
        "reopen > ",
        "Enter: reopen it where it was . Esc: cancel",
    );
    let choice = tm::fed(&mut c, &input);
    Ok(choice
        .split('\t')
        .next()
        .and_then(|i| i.parse::<usize>().ok())
        .and_then(|i| rows.get(i))
        .cloned())
}

/// The newest closed session named `name` or `<server>/<session>`, saying so when it is one of
/// several.
fn named(rows: &[Closed], name: &str) -> Option<Closed> {
    let mut hits = rows
        .iter()
        .filter(|r| r.2 == name || format!("{}/{}", r.1, r.2) == name);
    let first = hits.next()?;
    if hits.next().is_some() {
        eprintln!(
            "tmx: more than one session named '{name}' closed; taking the newest, {}/{} (name one as <server>/<session>)",
            first.1, first.2
        );
    }
    Some(first.clone())
}

/// recent [--list | <session> | <server>/<session>]: reopen a session closed in the last week, in
/// the directory it was in, through the picker when none is named.
pub fn recent(arg: &str) -> i32 {
    let rows = closed();
    let pick = match arg {
        "--list" => {
            rows.iter().for_each(|r| println!("{}", display(r)));
            return 0;
        }
        "" => match picked(&rows) {
            Ok(Some(r)) => r,
            Ok(None) => return 0,
            Err(rc) => return rc,
        },
        name => match named(&rows, name) {
            Some(r) => r,
            None => {
                return die(&format!(
                    "no session '{name}' closed in the last {RECENT_DAYS} days (tmx recent --list)"
                ))
            }
        },
    };
    let (_, srv, sess, dir) = pick;
    if worlds::hidden(&srv) {
        return die(&format!(
            "'{srv}' is hidden on this machine ({}/hidden)",
            worlds::dir().display()
        ));
    }
    // A declared session is ensure's to start, from its manifest.
    if worlds::of_session(&sess).is_none()
        && !tm::has(&srv, &sess)
        && !tm::ok(&srv, &["new-session", "-d", "-s", &sess, "-c", &dir])
    {
        return die(&format!("could not start {srv}/{sess} in {dir}"));
    }
    land::enter(&srv, &sess)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{calls::Script, Scratch};

    fn state(s: &Script, d: &Scratch) {
        s.env("XDG_STATE_HOME", &d.0.display().to_string())
            .env("HOME", &d.0.display().to_string());
    }

    #[test]
    fn a_mark_keeps_now_and_before_and_skips_a_client_that_moved_on() {
        let (s, d) = (Script::new(), Scratch::new("pl"));
        state(&s, &d);
        s.on(
            "list-clients -t =a",
            0,
            "/dev/pts/1\t@1\n/dev/pts/2\t@9\n",
            "",
        )
        .on("list-clients -t =a", 0, "/dev/pts/1\t@2\n", "")
        .ok("display-message", "/srv\n");
        let m = |w: &str| mark(&["/tmp/x/hub", "a", w].map(String::from));
        assert_eq!(m("@1"), 0);
        assert_eq!(m("@2"), 0);
        assert_eq!(
            before("/dev/pts/1"),
            Some(("hub".into(), "a".into(), "@1".into()))
        );
        assert!(
            !place_file("/dev/pts/2").exists(),
            "a client on another window is not marked"
        );
        assert!(seen_file("hub", "a").exists());
    }

    #[test]
    fn a_session_name_is_percent_encoded_in_its_record() {
        let (s, d) = (Script::new(), Scratch::new("se"));
        state(&s, &d);
        assert!(seen_file("hub", "a b/c").ends_with("hub__a%20b%2Fc"));
    }

    #[test]
    fn recent_lists_only_closed_sessions_within_the_window() {
        let (s, d) = (Script::new(), Scratch::new("re"));
        state(&s, &d);
        s.clock(1_000_000);
        let dir = tm::state("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        let home = d.0.display().to_string();
        std::fs::write(
            dir.join("hub__open"),
            format!("999000\thub\topen\t{home}\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join("hub__shut"),
            format!("996400\thub\tshut\t{home}\n"),
        )
        .unwrap();
        std::fs::write(dir.join("hub__old"), format!("1\thub\told\t{home}\n")).unwrap();
        // files::replace's temp of a record mid-write.
        std::fs::write(
            dir.join(".hub__tmp.1.0"),
            format!("996400\thub\ttmp\t{home}\n"),
        )
        .unwrap();
        s.on("has-session -t =open", 0, "", "")
            .on("has-session", 1, "", "");
        let rows = closed();
        assert_eq!(
            rows.iter().map(|r| r.2.as_str()).collect::<Vec<_>>(),
            ["shut"]
        );
        assert!(
            !dir.join("hub__old").exists(),
            "a record past the window is deleted"
        );
        assert!(
            display(&rows[0]).ends_with("hub/shut  ~"),
            "{}",
            display(&rows[0])
        );
    }
}
