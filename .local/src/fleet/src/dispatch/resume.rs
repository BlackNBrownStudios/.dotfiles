//! Starting an ended session again, for the tools of the crate that ask dispatch to (agent-ask's
//! reopen on an answer). `start` reads the entry's environment (start_session: the trainee load and the walk env),
//! so this runs dispatch's own command for it; a caller names what to resume and never the command.

use super::sys::{last_line, TOOL};
use crate::ask::sys::{run, Opt};

/// The session to resume and where.
pub struct Resume<'a> {
    pub project: &'a str,
    /// The tmux server, session and window it opens in.
    pub server: &'a str,
    pub session: &'a str,
    pub window: &'a str,
    pub cwd: &'a str,
    pub sid: &'a str,
    /// What it is told first; empty for nothing.
    pub prompt: &'a str,
    /// The queue item the run is on; empty re-attaches the session's live one.
    pub item: &'a str,
    /// Who asked, as the item records it (`START_ORIGIN`), so a run an agent started never reads as
    /// the human's own resume. Read only with an item.
    pub origin: &'a str,
}

impl Resume<'_> {
    fn words(&self) -> Vec<&str> {
        let mut w = vec![TOOL, "start", "--project", self.project];
        w.extend(["--server", self.server, "--session", self.session]);
        w.extend(["--window", self.window, "--cwd", self.cwd]);
        w.extend(["--resume", self.sid]);
        for (flag, v) in [("--prompt", self.prompt), ("--item", self.item)] {
            if !v.is_empty() {
                w.extend([flag, v]);
            }
        }
        w
    }

    /// Open it. Err is the start's last line, the one that says why.
    pub fn start(&self) -> Result<(), String> {
        let origin = [("START_ORIGIN", self.origin)];
        let o = Opt {
            capture_err: true,
            env: if self.item.is_empty() { &[] } else { &origin },
            ..Opt::default()
        };
        let r = run(&self.words(), &o);
        if r.ok() {
            Ok(())
        } else {
            Err(last_line(&r))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_and_an_item_are_named_only_when_there_is_one() {
        let bare = Resume {
            project: "demo",
            server: "lab",
            session: "demo",
            window: "ask-1",
            cwd: "/w",
            sid: "sid-8",
            prompt: "",
            item: "",
            origin: "ask",
        };
        let words = "fleet-dispatch start --project demo --server lab --session demo --window ask-1 --cwd /w --resume sid-8";
        assert_eq!(bare.words().join(" "), words);
        let full = Resume {
            prompt: "go on",
            item: "ask-1",
            ..bare
        };
        assert_eq!(full.words()[14..], ["--prompt", "go on", "--item", "ask-1"]);
    }
}
