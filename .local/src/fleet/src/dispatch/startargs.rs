//! The arguments of `fleet-dispatch start` (plan P234): its flag loop and the combinations that mean
//! nothing, each refused with exit 2 before anything is read. startrun.rs runs what they ask.

/// One start's arguments, as typed.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Args {
    /// The board the --row is on: human unless --agent.
    pub lane: String,
    pub now: bool,
    pub queue_only: bool,
    pub mode: String,
    pub project: String,
    pub prof: String,
    pub key: String,
    pub server: String,
    pub model: String,
    pub brief_file: String,
    pub resume: String,
    pub cwd: String,
    pub session: String,
    pub window: String,
    pub area: String,
    pub item: String,
    pub harness: String,
    pub host: String,
    pub prompt: String,
}

const VALUED: &[&str] = &[
    "--project",
    "--profile",
    "--row",
    "--server",
    "--model",
    "--brief",
    "--resume",
    "--cwd",
    "--session",
    "--window",
    "--area",
    "--item",
    "--harness",
    "--host",
    "--mode",
    "--prompt",
];

/// A row id typed in either case (`AR-12`) is written lower-case; any other key stays as typed.
fn row_key(key: &str) -> String {
    let (head, n) = key.split_once('-').unwrap_or((key, ""));
    let id = (2..=4).contains(&head.len())
        && head.bytes().all(|b| b.is_ascii_alphabetic())
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit());
    if id {
        key.to_ascii_lowercase()
    } else {
        key.to_string()
    }
}

/// The start's arguments, or why they are none (said with exit 2).
pub(super) fn parse(words: &[String]) -> Result<Args, String> {
    let mut a = Args {
        lane: "human".into(),
        ..Args::default()
    };
    let mut i = 0;
    while i < words.len() {
        let flag = words[i].as_str();
        match flag {
            "--agent" => a.lane = "agent".into(),
            "--now" => a.now = true,
            "--queue-only" => a.queue_only = true,
            f if VALUED.contains(&f) => {
                let value = words.get(i + 1).filter(|v| !v.is_empty());
                let Some(v) = value.cloned() else {
                    return Err(format!("{flag} needs a value"));
                };
                let slot = match flag {
                    "--mode" => &mut a.mode,
                    "--project" => &mut a.project,
                    "--profile" => &mut a.prof,
                    "--row" => &mut a.key,
                    "--server" => &mut a.server,
                    "--model" => &mut a.model,
                    "--brief" => &mut a.brief_file,
                    "--resume" => &mut a.resume,
                    "--cwd" => &mut a.cwd,
                    "--session" => &mut a.session,
                    "--window" => &mut a.window,
                    "--area" => &mut a.area,
                    "--item" => &mut a.item,
                    "--harness" => &mut a.harness,
                    "--host" => &mut a.host,
                    _ => &mut a.prompt,
                };
                *slot = if flag == "--row" { row_key(&v) } else { v };
                i += 1;
            }
            _ => return Err(format!("unknown argument: {flag}")),
        }
        i += 1;
    }
    Ok(a)
}

/// The first flag combination that means nothing, refused with exit 2.
pub(super) fn check(a: &Args) -> Option<String> {
    let set = |s: &str| !s.is_empty();
    let brief = set(&a.brief_file);
    if set(&a.harness) && set(&a.resume) {
        return Some("--harness starts an item; a resume stays on what it ran".into());
    }
    if set(&a.harness) && !set(&a.item) {
        return Some("--harness needs --item".into());
    }
    if set(&a.prompt) && !set(&a.resume) {
        return Some("--prompt is the first message of a --resume".into());
    }
    if a.prompt.starts_with('-') {
        return Some("--prompt cannot start with -: claude would read it as a flag".into());
    }
    if !matches!(a.mode.as_str(), "" | "oneshot" | "plan") {
        return Some(format!("--mode is oneshot or plan, not {}", a.mode));
    }
    if set(&a.mode) && !brief {
        return Some("--mode sets the item --brief makes; a queued item keeps its own".into());
    }
    if a.queue_only && !brief {
        return Some(
            "--queue-only leaves the item --brief makes to a pass, so it needs --brief".into(),
        );
    }
    if a.now && !brief {
        return Some(
            "--now starts a --row past its #after gates and open #of/ children, so it needs --brief".into(),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Result<Args, String> {
        parse(&words.iter().map(|w| w.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn each_flag_lands_in_its_field_and_a_row_id_is_lower_cased() {
        let a = args(&[
            "--agent",
            "--now",
            "--queue-only",
            "--project",
            "p",
            "--profile",
            "f",
            "--row",
            "AR-12",
            "--server",
            "s",
            "--model",
            "m",
            "--brief",
            "b",
            "--resume",
            "r",
            "--cwd",
            "c",
            "--session",
            "n",
            "--window",
            "w",
            "--area",
            "a",
            "--item",
            "i",
            "--harness",
            "h",
            "--host",
            "o",
            "--mode",
            "plan",
            "--prompt",
            "hi",
        ])
        .unwrap();
        let want = Args {
            lane: "agent".into(),
            now: true,
            queue_only: true,
            mode: "plan".into(),
            project: "p".into(),
            prof: "f".into(),
            key: "ar-12".into(),
            server: "s".into(),
            model: "m".into(),
            brief_file: "b".into(),
            resume: "r".into(),
            cwd: "c".into(),
            session: "n".into(),
            window: "w".into(),
            area: "a".into(),
            item: "i".into(),
            harness: "h".into(),
            host: "o".into(),
            prompt: "hi".into(),
        };
        assert_eq!(a, want);
        assert_eq!(args(&[]).unwrap().lane, "human");
    }

    #[test]
    fn only_a_row_id_is_lower_cased() {
        assert_eq!(row_key("UCP-4835"), "ucp-4835");
        for kept in ["A-1", "ABCDE-1", "AR-", "AR-1x", "A1-2", "Fix the Thing"] {
            assert_eq!(row_key(kept), kept, "{kept}");
        }
    }

    #[test]
    fn an_unknown_flag_and_a_flag_with_no_value_are_refused() {
        assert_eq!(args(&["--bogus"]).unwrap_err(), "unknown argument: --bogus");
        assert_eq!(args(&["item"]).unwrap_err(), "unknown argument: item");
        assert_eq!(args(&["--item"]).unwrap_err(), "--item needs a value");
        assert_eq!(args(&["--item", ""]).unwrap_err(), "--item needs a value");
    }

    #[test]
    fn each_combination_that_means_nothing_is_refused_in_order() {
        let no = |words: &[&str]| check(&args(words).unwrap());
        let some = |s: &str| Some(s.to_string());
        assert_eq!(no(&["--item", "i"]), None);
        assert_eq!(
            no(&["--harness", "h", "--resume", "r"]),
            some("--harness starts an item; a resume stays on what it ran")
        );
        assert_eq!(no(&["--harness", "h"]), some("--harness needs --item"));
        assert_eq!(
            no(&["--prompt", "p"]),
            some("--prompt is the first message of a --resume")
        );
        assert_eq!(
            no(&["--resume", "r", "--prompt", "-x"]),
            some("--prompt cannot start with -: claude would read it as a flag")
        );
        assert_eq!(
            no(&["--mode", "x", "--brief", "b"]),
            some("--mode is oneshot or plan, not x")
        );
        assert_eq!(
            no(&["--mode", "plan"]),
            some("--mode sets the item --brief makes; a queued item keeps its own")
        );
        assert_eq!(
            no(&["--queue-only"]),
            some("--queue-only leaves the item --brief makes to a pass, so it needs --brief")
        );
        assert_eq!(no(&["--now"]), some("--now starts a --row past its #after gates and open #of/ children, so it needs --brief"));
        assert_eq!(
            no(&["--now", "--queue-only", "--mode", "oneshot", "--brief", "b"]),
            None
        );
    }
}
