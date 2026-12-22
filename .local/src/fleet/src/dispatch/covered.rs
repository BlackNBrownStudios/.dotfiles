//! `covered`: the projects whose agent rows an untagged worker takes, one a line. inbox-triage's
//! lane rule reads it, so a line for one of them is filed where the worker reads.

use super::sys;
use super::walk::Workers;
use crate::call::say;
use crate::dispatch_conf::{Conf, EX_CONFIG};
use crate::switches;
use std::collections::BTreeSet;
use std::path::Path;

/// The stage agents build from. A draft is still a concept, and no stage is the human's question.
const FLOOR: &str = "dev";

/// The first hashtag of `vocab` in the page's head, all above its first `## ` heading: a tag below
/// it is a fact about one task. One outside the vocabulary is ignored.
fn head_tag<'a>(page: &str, vocab: &[&'a str]) -> Option<&'a str> {
    page.lines()
        .take_while(|l| !l.starts_with("## "))
        .flat_map(str::split_whitespace)
        .filter_map(|w| w.strip_prefix('#'))
        .find_map(|w| {
            let tag: String = w
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(*c))
                .collect();
            vocab.iter().find(|v| **v == tag).copied()
        })
}

/// Whether `stage` is on the ladder at the floor or above.
pub(super) fn dispatchable(stage: &str, ladder: &[&str]) -> bool {
    let at = |s: &str| ladder.iter().position(|l| *l == s);
    matches!((at(stage), at(FLOOR)), (Some(s), Some(f)) if s >= f)
}

/// The stage the project's front page declares; None, with why said, when no page can be named. The
/// page is notes' answer: `notes projects --stage` writes to that file, and a copy of its rule here
/// read no stage for every playground game (ar-4945).
pub(super) fn stage<'a>(sheet: &str, ladder: &[&'a str]) -> Option<&'a str> {
    page_stage(&front_page(sheet)?, ladder)
}

/// The project's front page, or None with why said.
pub(super) fn front_page(sheet: &str) -> Option<String> {
    let dir = Path::new(sheet).parent()?.to_string_lossy();
    let page = sys::read(&["notes", "projects", "--front-page", &dir], None).out;
    if page.is_empty() {
        say(
            sys::TOOL,
            &format!("notes projects --front-page printed no path for {dir}"),
        );
        return None;
    }
    Some(page)
}

/// The stage `page` declares: none for a page with no tag of the ladder, or one that is not there.
pub(super) fn page_stage<'a>(page: &str, ladder: &[&'a str]) -> Option<&'a str> {
    let text = std::fs::read(page).unwrap_or_default();
    head_tag(&String::from_utf8_lossy(&text), ladder)
}

pub fn verb(_: &[String]) -> i32 {
    let conf = Conf::load().and_then(|c| Ok((c.need("DISPATCH_PROFILES")?, switches::off_list()?)));
    let (profiles, off) = match conf {
        Ok(c) => c,
        Err(why) => {
            say(sys::TOOL, &why);
            return EX_CONFIG;
        }
    };
    let file = sys::var("DISPATCH_WORKERS").map_or_else(
        || agent_core::session::home().join(".config/fleet-dispatch/workers.json"),
        Into::into,
    );
    // which lane a worker reads is all that is asked, so no tier ceiling is laid on
    match Workers::load(&file, i64::MAX) {
        Ok(w) if w.reads_untagged("agent") => {}
        Ok(_) => return 0,
        Err(why) => {
            say(sys::TOOL, &format!("covered: {why}"));
            return 1;
        }
    }
    let stages = sys::var("LAB_STAGES")
        .unwrap_or_else(|| sys::read(&["notes", "projects", "--stages"], None).out);
    let ladder: Vec<&str> = stages.split_whitespace().collect();
    if ladder.is_empty() {
        say(
            sys::TOOL,
            "covered: notes projects --stages printed nothing: no project stage can be read",
        );
        return 1;
    }
    let map = project_map::Registry::from_path(&sys::map_path());
    let mut out = BTreeSet::new();
    for profile in profiles.split_whitespace() {
        let list = sys::read(&["notes", "--profile", profile, "projects"], None).out;
        for l in list.lines() {
            let mut f = l.split('\t');
            let (name, sheet) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
            if name.is_empty() || off.split_whitespace().any(|p| p == name) {
                continue;
            }
            let repo = map.as_ref().and_then(|m| m.repo_path(name));
            if repo.is_some_and(|r| Path::new(r).is_dir())
                && stage(sheet, &ladder).is_some_and(|s| dispatchable(s, &ladder))
            {
                out.insert(name.to_string());
            }
        }
    }
    for name in out {
        println!("{name}");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    const LADDER: [&str; 5] = ["draft", "dev", "alpha", "beta", "prod"];

    #[test]
    fn a_stage_is_the_first_ladder_tag_above_the_rows() {
        let tag = |t: &str| head_tag(t, &LADDER);
        assert_eq!(
            tag("# App\nurgent #urgent #Beta, #dev\n## Rows\n"),
            Some("beta")
        );
        // NEGATIVE CONTROLS: a task's tag, and a heading of one word more
        assert_eq!(tag("# App\n## Rows\n- fix #dev\n"), None);
        assert_eq!(tag(""), None);
    }

    #[test]
    fn agents_build_from_dev_on() {
        assert!(dispatchable("dev", &LADDER) && dispatchable("prod", &LADDER));
        assert!(!dispatchable("draft", &LADDER) && !dispatchable("gone", &LADDER));
        assert!(!dispatchable("beta", &["draft", "beta"]));
    }
}
