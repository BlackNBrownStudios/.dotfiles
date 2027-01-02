//! What a plan is called where a row names it: its `# ` heading's first clause, since a plan's
//! file name is the planner's random words (`can-we-backfill-entier-snuggly-bachman`). The
//! phases checklist itself is read by the fleet crate's `plans.rs` alone.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::SystemTime;

use crate::text::{cap, clean, TITLE_MAX};

/// The longest plan name a row shows.
pub const NAME_MAX: usize = 48; // limit(size): bounds a plan name shown in a row
/// A heading this far down the file is not the plan's title: `name` reads no further.
const HEAD_LINES: usize = 20;

/// The file name without its directory and `.md`.
pub fn base(path: &str) -> &str {
    agent_core::paths::stem(
        path.rsplit('/').next().unwrap_or(path),
        agent_core::paths::MD,
    )
}

/// A subject before `: ` this long names the plan alone; a shorter one (`DodginBalls`) keeps
/// the words after it.
const SUBJECT_MIN: usize = 16;

/// The name from a plan's text: its heading (`fleet_store::plans::heading`) up to the first clause
/// break (`, `, `; `, ` (`, ` - `, or `: ` after a subject of `SUBJECT_MIN`), capped at
/// `NAME_MAX`. None when the text has no heading.
pub fn name_of(text: &str) -> Option<String> {
    let head = fleet_store::plans::heading(text)?;
    let head = head.as_str();
    let colon = head
        .find(": ")
        .filter(|i| head[..*i].chars().count() >= SUBJECT_MIN);
    let cut = [", ", "; ", " (", " - "]
        .iter()
        .filter_map(|b| head.find(b))
        .chain(colon)
        .min()
        .map_or(head, |i| &head[..i]);
    let cut = cut.trim();
    (!cut.is_empty()).then(|| cap(cut, NAME_MAX))
}

/// The label a phase's words lead with, as `P<n>`, and the words after it: `P9 live stage`,
/// `P2b. Split`, `Phase 5 Look: x`. None when they lead with none.
pub fn own_label(words: &str) -> Option<(String, &str)> {
    let rest = words
        .strip_prefix("Phase ")
        .or_else(|| words.strip_prefix('P'))?;
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    let after = &rest[digits..];
    let letter = usize::from(after.starts_with(|c: char| c.is_ascii_lowercase()));
    let tail = after[letter..]
        .strip_prefix(['.', ':'])
        .unwrap_or(&after[letter..]);
    let tail = tail.strip_prefix(' ')?.trim_start();
    (!tail.is_empty()).then(|| (format!("P{}", &rest[..digits + letter]), tail))
}

/// A plan's file where it is now (`plan_file`): `plan` itself when it is a path, else where the planner writes one by that
/// name (`ucp-145` in fleet-sessions' rows, `<plan file>` in an old title).
pub fn path(plan: &str) -> String {
    path_in(&home(), plan)
}

/// The home directory the planner's files are under, `""` when `HOME` is unset.
pub fn home() -> String {
    agent_core::paths::home_or_empty_string()
}

/// [`path`] under `home`.
fn path_in(home: &str, plan: &str) -> String {
    if plan.contains('/') {
        return agent_core::paths::plan_file(plan);
    }
    agent_core::paths::plan_file(&format!("{home}/.claude/plans/{plan}.md"))
}

/// The plan file, phase tag and words of a title `agent-queue add --plan` built before titles
/// were the phase's own words: `<plan-file> P4+5: <words>`. None for any other title.
pub fn legacy(title: &str) -> Option<(&str, &str, &str)> {
    let (base, rest) = title.split_once(' ')?;
    let (tag, words) = rest.split_once(": ")?;
    let nums = tag.strip_prefix('P')?;
    let numbered = !nums.is_empty()
        && nums
            .split('+')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let plain = base.contains('-') && !base.contains([':', '/']);
    (plain && numbered).then_some((base, tag, words.trim_start()))
}

/// `title` without the `<plan-file> P4: ` a [`legacy`] title leads with, whether or not the plan file
/// exists; any other title as it is. The board's `Shown::title` and the Projects card's running
/// rows read a hand-typed phase title by it.
pub fn words(title: &str) -> &str {
    legacy(title).map_or(title, |(.., w)| w)
}

/// A plan phase's title as every view says it: (`<plan name> P5`, `<phase words>`), the plan
/// by its heading ([`named`]) in place of the file name `agent-queue add --plan` titles it with,
/// the words [`clean`] and capped at [`TITLE_MAX`]. `plan` is the plan file and phase numbers
/// (`4 5`) a queue item records; without them a title in the [`legacy`] shape (a board row, an
/// item promoted from one) is split when its plan file exists under `home` ([`home`]). A
/// one-phase title takes the label its words lead with (`P9 live stage`) over its checklist
/// place. None for any other title. The Queue tab and the Board both title a phase by it, so
/// the two never differ.
pub fn split_title(
    home: &str,
    title: &str,
    plan: Option<(&str, &str)>,
) -> Option<(String, String)> {
    let path = |b: &str| path_in(home, b);
    let (plan, tag, words, one) = match (plan, legacy(title)) {
        (Some((plan, phases)), old) => {
            let words = old
                .filter(|(b, ..)| *b == base(plan))
                .map_or(title, |(.., w)| w);
            let phases: Vec<&str> = phases.split_whitespace().collect();
            let tag = format!("P{}", phases.join("+"));
            (path(plan), tag, words, phases.len() == 1)
        }
        (None, Some((b, tag, words))) if Path::new(&path(b)).is_file() => {
            (path(b), tag.to_string(), words, !tag.contains('+'))
        }
        _ => return None,
    };
    let (label, words) = one
        .then(|| own_label(words))
        .flatten()
        .unwrap_or((tag, words));
    let words = cap(clean(words).words(), TITLE_MAX);
    Some((format!("{} {label}", named(&plan)), words))
}

/// The plan's name, else its file name when it cannot be read or has no heading.
pub fn name(path: &str) -> String {
    use std::io::BufRead;
    std::fs::File::open(Path::new(path))
        .ok()
        .map(|f| {
            let lines = std::io::BufReader::new(f).lines().take(HEAD_LINES);
            lines.map_while(Result::ok).collect::<Vec<_>>().join("\n")
        })
        .and_then(|t| name_of(&t))
        .unwrap_or_else(|| base(path).to_string())
}

/// Each plan file's name and the (mtime, size) it was read at, one map for the whole process
/// (`spend_history` stamps its files the same way).
type Stamp = Option<(SystemTime, u64)>;
static NAMES: LazyLock<Mutex<HashMap<String, (Stamp, String)>>> = LazyLock::new(Mutex::default);

/// `name`, shared by every view in the process (Queue, Home, Sessions, the Log, pages): a file
/// is read once however many rows name it, and again only when its stamp moves, so a
/// long-running hub or agent-web sees a heading edit. The read runs outside the lock.
pub fn named(path: &str) -> String {
    let stamp = std::fs::metadata(path)
        .and_then(|m| Ok((m.modified()?, m.len())))
        .ok();
    let names = || NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, n)) = names().get(path).filter(|(at, _)| *at == stamp) {
        return n.clone();
    }
    let n = name(path);
    names().insert(path.to_string(), (stamp, n.clone()));
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_the_headings_first_clause_and_a_file_without_one_keeps_its_file_name() {
        let n = |t: &str| name_of(t);
        assert_eq!(
            n("# Systems you can see, every task under a feature\n").as_deref(),
            Some("Systems you can see")
        );
        assert_eq!(
            n("# DodginBalls: school days, choices and the morality meter").as_deref(),
            Some("DodginBalls: school days")
        );
        assert_eq!(
            n("# DodginBalls champion barks, phase 1 (one-shot)").as_deref(),
            Some("DodginBalls champion barks")
        );
        assert_eq!(
            n("intro\n\n# ar-527: inbox-plan red a106c8bd").as_deref(),
            Some("ar-527: inbox-plan red a106c8bd")
        );
        assert_eq!(
            n("# Hub consolidation: one 7-tab layout for the hub TUI and agent-web").as_deref(),
            Some("Hub consolidation")
        );
        let long = n("# One layout for the hub TUI and agent-web and every phone that reads them")
            .unwrap();
        assert!(
            long.chars().count() <= NAME_MAX + 3 && long.ends_with("..."),
            "{long}"
        );
        assert_eq!(
            n("# Boards you can read: one source of truth").as_deref(),
            Some("Boards you can read")
        );
        assert_eq!(
            n("# Codex on par: full integration").as_deref(),
            Some("Codex on par: full integration")
        );
        assert_eq!(n("## Phases\n- [ ] one"), None);
        assert_eq!(
            n("```sh\n# run this first\n```\n# Real title, more").as_deref(),
            Some("Real title"),
            "a comment in a fence is not the heading"
        );
        assert_eq!(n("# , oops"), None);
        assert_eq!(
            n("---\n# a yaml comment\n---\n~~~\n# in a tilde fence\n~~~\n# Real title, more")
                .as_deref(),
            Some("Real title"),
            "front matter and a ~~~ fence hold no heading, as fleet's plans read them"
        );
        assert_eq!(
            n("# Fix #123 <b>: x").as_deref(),
            Some("Fix 123 b: x"),
            "cleaned as a board row's title (`title_clean`)"
        );
        assert_eq!(name("/nonexistent/quiet-ocean.md"), "quiet-ocean");
    }

    #[test]
    fn the_shared_name_is_read_again_only_when_the_file_changes() {
        let dir = std::env::temp_dir().join(format!("plans-named-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("quiet-ocean.md");
        let p = plan.to_str().unwrap();
        let write = |text: &str, secs: u64| {
            std::fs::write(&plan, text).unwrap();
            let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            std::fs::File::options()
                .write(true)
                .open(&plan)
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        write("# First name, more\n", 1_000);
        assert_eq!(named(p), "First name");
        write("# Same size cached\n", 1_000);
        assert_eq!(
            named(p),
            "First name",
            "an unchanged mtime and size keep the cached name"
        );
        write("# Second name, edited\n", 2_000);
        assert_eq!(
            named(p),
            "Second name",
            "a heading edit shows without a restart"
        );
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(
            named(p),
            "quiet-ocean",
            "a removed plan falls back to its file name"
        );
    }

    #[test]
    fn an_archived_plan_keeps_its_heading_as_its_name() {
        let d = std::env::temp_dir().join(format!("plans-archived-{}", std::process::id()));
        let live = d.join("plans/_live");
        std::fs::create_dir_all(&live).unwrap();
        std::fs::create_dir_all(d.join("plans/_archive/_live")).unwrap();
        std::fs::create_dir_all(d.join(".claude")).unwrap();
        std::os::unix::fs::symlink(&live, d.join(".claude/plans")).unwrap();
        std::fs::write(
            d.join("plans/_archive/_live/quiet-ocean.md"),
            "# Boards you can read: one source\n",
        )
        .unwrap();
        let home = d.to_str().unwrap();
        let was = live.join("quiet-ocean.md");
        assert_eq!(name(&path_in(home, "quiet-ocean")), "Boards you can read");
        assert_eq!(
            split_title(home, "Fourth thing", Some((was.to_str().unwrap(), "4"))),
            Some(("Boards you can read P4".into(), "Fourth thing".into()))
        );
        assert_eq!(
            split_title(home, "quiet-ocean P4: Fourth thing", None),
            Some(("Boards you can read P4".into(), "Fourth thing".into()))
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_legacy_title_splits_into_plan_file_tag_and_words() {
        assert_eq!(
            legacy("quiet-ocean P4+5: Fourth thing"),
            Some(("quiet-ocean", "P4+5", "Fourth thing"))
        );
        for other in [
            "DodginBalls: school days",
            "quiet-ocean P: x",
            "sc-bar-26: bots P2: x",
            "../x-y P2: z",
            "quiet-ocean P4 x",
            "solo P2: x",
        ] {
            assert_eq!(legacy(other), None, "{other}");
        }
    }

    #[test]
    fn a_phases_own_label_is_read_and_ordinary_words_are_not() {
        let l = |w: &str| own_label(w).map(|(a, b)| (a, b.to_string()));
        assert_eq!(l("P9 live stage"), Some(("P9".into(), "live stage".into())));
        assert_eq!(
            l("Phase 5 Look: halo"),
            Some(("P5".into(), "Look: halo".into()))
        );
        assert_eq!(
            l("P2b. Split the gate"),
            Some(("P2b".into(), "Split the gate".into()))
        );
        assert_eq!(l("P0: Close-out"), Some(("P0".into(), "Close-out".into())));
        for plain in [
            "Playtests the human can work",
            "PR body lines",
            "P5",
            "Phase one",
            "P12x3 grid",
        ] {
            assert_eq!(l(plain), None, "{plain}");
        }
    }
}
