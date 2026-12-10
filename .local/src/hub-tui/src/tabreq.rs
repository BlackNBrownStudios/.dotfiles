//! `hub tab <name>`: ask the running hub to show a page. The running hub listens on a Unix
//! socket, so a request arrives as an event and needs no file watch (inotify can be full: an
//! open Unity Editor takes nearly all of it). With no hub listening, the request is left in a
//! file that the next hub to start takes, which is how a Prefix key that creates hub:board
//! lands on its page. A request is the tab's name, then for the Projects tab an optional word:
//! a project (`projects bnb/demo`, what the projects popup sends to land on one project's rows),
//! an inner tab (`projects all`), Board searched (`projects all id:=ar-1`, a row's link), or
//! for Infra the section to open (`infra ci`, what `hub tab ci` sends).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

use crate::app::{Msg, Tab};

/// A guard on reading one request: the client writes a word and closes.
const READ_GUARD: Duration = Duration::from_secs(1);

/// `$XDG_STATE_HOME/hub` (default `~/.local/state/hub`): the request file and the socket.
pub fn dir() -> PathBuf {
    agent_core::paths::state_home().join("hub")
}

/// A page to show, and the word it opens with: on Projects a project, an inner tab or a search
/// of Board, elsewhere a section.
pub type Req = (Tab, Option<String>);

/// `projects bnb/demo` -> (Projects, Some("bnb/demo")), `ci` -> (Infra, Some("ci")), and the
/// retired `board` -> (Projects, Some("board")), the section that is Board (`board <search>`
/// is Board searched); any other bare name has no query.
pub fn parse(s: &str) -> Option<Req> {
    let (t, q) = s
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((s.trim(), ""));
    let asked = q.trim();
    // A retired name that became a section (`ci`) asks for that section of its new tab.
    let q = Some(asked.to_string())
        .filter(|q| !q.is_empty())
        .or_else(|| hub_core::layout::section(t).map(String::from));
    let tab = Tab::parse(t)?;
    // A section that moved to another tab (`fleet tokens`) asks for it there, matched by the name
    // as asked so a retired tab's own rows still match; one that opens a table under a chip
    // (`infra cloud`) keeps its word, which the tab knows.
    if let Some((to, sec)) = q
        .as_deref()
        .filter(|q| hub_core::layout::moved_chip(t, q).is_none())
        .and_then(|q| hub_core::layout::moved(t, q))
    {
        // A moved name that opens a search (`releases runs`) asks for the table searched.
        let asked = match hub_core::layout::moved_query(t, q.as_deref().unwrap_or("")) {
            Some(search) => format!("{sec} {search}"),
            None => sec.to_string(),
        };
        return Some((Tab::parse(to.title)?, Some(asked)));
    }
    // Any other word on a retired tab that held pages (`fleet inbox-triage`) is that record's
    // page where it lives now, as `#fleet/<runner>` is on the web: `fleet shepherd` is the
    // runner named shepherd, never Sessions' Shepherd inner tab.
    if let Some((to, arg)) = hub_core::links::retired_tab_page(t, asked).and_then(|l| l.tab_args())
    {
        return Some((Tab::parse(to)?, Some(arg)));
    }
    // The Tasks list is agent-web's, and its stage and source terms mean nothing on the TUI's
    // Board, so a request for it opens Projects' Board with no search.
    if tab == Tab::Tasks {
        return Some((Tab::Projects, Some("board".into())));
    }
    Some((tab, q))
}

/// Send `t` to the hub listening in `dir`, else leave it in `dir/tab` for the next one.
pub fn request(dir: &Path, t: Tab, query: Option<&str>) -> std::io::Result<()> {
    let mut word = t.title().to_lowercase();
    if let Some(q) = query.map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")) {
        if !q.is_empty() {
            word = format!("{word} {q}");
        }
    }
    if let Ok(mut s) = UnixStream::connect(dir.join("tab.sock")) {
        if writeln!(s, "{word}").is_ok() {
            return Ok(());
        }
    }
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join("tab.tmp");
    std::fs::write(&tmp, word)?;
    std::fs::rename(&tmp, dir.join("tab"))
}

/// Take the request left while no hub ran: read it and remove it, so it is acted on once.
pub fn take(dir: &Path) -> Option<Req> {
    let f = dir.join("tab");
    let s = std::fs::read_to_string(&f).ok()?;
    let _ = std::fs::remove_file(&f);
    parse(&s)
}

/// Listen for requests, unless another hub already does (None: that one gets them). A socket
/// left by a hub that died answers nothing and is replaced.
pub fn listen(dir: &Path) -> std::io::Result<Option<UnixListener>> {
    let sock = dir.join("tab.sock");
    if UnixStream::connect(&sock).is_ok() {
        return Ok(None);
    }
    std::fs::create_dir_all(dir)?;
    let _ = std::fs::remove_file(&sock);
    UnixListener::bind(&sock).map(Some)
}

/// Turn each request on `l` into a `Msg::Tab`, until the app is gone.
pub fn serve(l: UnixListener, tx: Sender<Msg>) {
    for s in l.incoming().flatten() {
        let _ = s.set_read_timeout(Some(READ_GUARD));
        let mut line = String::new();
        if BufReader::new(s).read_line(&mut line).is_err() {
            continue;
        }
        if let Some((t, q)) = parse(&line) {
            if tx.send(Msg::Tab(t, q)).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A fresh directory for one test, removed when the guard drops (pass or fail).
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Scratch {
            let d = std::env::temp_dir().join(format!("hub-tab-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            Scratch(d)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn with_no_hub_running_a_request_waits_in_the_file_and_is_taken_once() {
        let d = Scratch::new("file");
        // Tasks is asked for as Projects' Board (`parse`).
        for t in Tab::ALL.into_iter().filter(|t| *t != Tab::Tasks) {
            request(&d.0, t, None).unwrap();
            assert_eq!(take(&d.0), Some((t, None)));
            assert_eq!(take(&d.0), None, "a request is acted on once");
        }
        std::fs::write(d.0.join("tab"), "nonsense\n").unwrap();
        assert_eq!(take(&d.0), None);
        assert!(
            !d.0.join("tab").exists(),
            "a bad request is removed too, so it cannot stick"
        );
    }

    #[test]
    fn a_retired_name_that_became_a_section_asks_for_it() {
        assert_eq!(parse("ci"), Some((Tab::Infra, Some("ci".into()))));
        assert_eq!(
            parse("Machines"),
            Some((Tab::Infra, Some("machines".into())))
        );
        assert_eq!(parse("jobs"), Some((Tab::Infra, Some("jobs".into()))));
        assert_eq!(parse("infra"), Some((Tab::Infra, None)));
        assert_eq!(parse("infra ci"), Some((Tab::Infra, Some("ci".into()))));
        assert_eq!(parse("today"), Some((Tab::Log, Some("day".into()))));
    }

    #[test]
    fn release_runs_asks_for_infras_runs_under_the_release_search() {
        assert_eq!(
            parse("releases runs"),
            Some((Tab::Infra, Some("runs release:*".into())))
        );
        assert_eq!(
            parse("releases builds"),
            Some((Tab::Infra, Some("runs".into())))
        );
    }

    #[test]
    fn a_section_that_moved_off_fleet_asks_for_it_on_costs() {
        assert_eq!(
            parse("fleet tokens"),
            Some((Tab::Costs, Some("tokens".into())))
        );
        assert_eq!(
            parse("Fleet LANGFUSE"),
            Some((Tab::Costs, Some("langfuse".into())))
        );
        assert_eq!(
            parse("fleet accounts"),
            Some((Tab::Costs, Some("burn".into())))
        );
        // Negative control: Costs' own words are left alone.
        assert_eq!(
            parse("costs tokens"),
            Some((Tab::Costs, Some("tokens".into())))
        );
    }

    #[test]
    fn fleet_lands_on_sessions_runners_and_a_runner_on_its_page() {
        assert_eq!(parse("fleet"), Some((Tab::Sessions, Some("fleet".into()))));
        assert_eq!(
            parse("fleet inbox-triage"),
            Some((Tab::Sessions, Some("runners/inbox-triage".into())))
        );
        assert_eq!(
            parse("Fleet workers"),
            Some((Tab::Sessions, Some("fleet".into()))),
            "a moved name follows MOVED, never a runner named workers"
        );
        // `fleet <word>` is always that runner's page, as `#fleet/<word>` is on the web: a
        // runner named like a Sessions inner tab still opens (rule 8).
        for name in ["shepherd", "runners", "Sessions"] {
            assert_eq!(
                parse(&format!("fleet {name}")),
                Some((Tab::Sessions, Some(format!("runners/{name}")))),
                "{name}"
            );
        }
        assert_eq!(
            parse("sessions shepherd"),
            Some((Tab::Sessions, Some("shepherd".into()))),
            "on the live tab the word is its inner tab"
        );
        // Negative control: a word on a live tab is never a retired tab's page.
        assert_eq!(
            parse("sessions inbox-triage"),
            Some((Tab::Sessions, Some("inbox-triage".into())))
        );
        // The request a runner's page sends round-trips through the file.
        let d = Scratch::new("runner");
        request(&d.0, Tab::Sessions, Some("runners/inbox-triage")).unwrap();
        assert_eq!(
            take(&d.0),
            Some((Tab::Sessions, Some("runners/inbox-triage".into())))
        );
    }

    #[test]
    fn a_board_request_carries_its_search_on_one_line() {
        let d = Scratch::new("query");
        request(&d.0, Tab::Projects, Some(" bnb/demo \n extra ")).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.0.join("tab")).unwrap(),
            "projects bnb/demo extra"
        );
        assert_eq!(
            take(&d.0),
            Some((Tab::Projects, Some("bnb/demo extra".into())))
        );
        assert_eq!(
            parse("board  "),
            Some((Tab::Projects, Some("board".into()))),
            "the old Board tab is Projects' Board inner tab"
        );
        assert_eq!(
            parse("tasks stage:running"),
            Some((Tab::Projects, Some("board".into()))),
            "the web's Tasks tab is Projects' Board here"
        );
        assert_eq!(parse("tasks"), Some((Tab::Projects, Some("board".into()))));
        assert_eq!(parse("nonsense bnb/demo"), None);
    }

    #[test]
    fn a_running_hub_gets_every_request_over_its_socket() {
        let d = Scratch::new("sock");
        let l = listen(&d.0).unwrap().expect("first hub listens");
        assert!(
            listen(&d.0).unwrap().is_none(),
            "a second hub leaves the socket to the first"
        );
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || serve(l, tx));
        for (t, q) in [
            (Tab::Sessions, Some("runners")),
            (Tab::Projects, Some("bnb/demo")),
            (Tab::Home, None),
        ] {
            request(&d.0, t, q).unwrap();
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Msg::Tab(got, gq)) => assert_eq!((got, gq.as_deref()), (t, q)),
                _ => panic!("no tab message for {t:?}"),
            }
        }
        assert!(!d.0.join("tab").exists(), "nothing left for the next hub");
    }

    #[test]
    fn a_socket_left_by_a_dead_hub_is_replaced_and_its_requests_go_to_the_file() {
        let d = Scratch::new("stale");
        drop(listen(&d.0).unwrap().unwrap());
        assert!(
            d.0.join("tab.sock").exists(),
            "the dead hub's socket is left"
        );
        request(&d.0, Tab::Log, None).unwrap();
        assert_eq!(take(&d.0), Some((Tab::Log, None)));
        assert!(
            listen(&d.0).unwrap().is_some(),
            "the next hub takes it over"
        );
    }
}
