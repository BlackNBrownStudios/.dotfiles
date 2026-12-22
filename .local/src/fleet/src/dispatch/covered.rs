//! `covered`: the projects whose agent rows an untagged worker takes, one a line. inbox-triage's
//! lane rule reads it, so a line for one of them is filed where the worker reads. It also says why a
//! project's rows are not listed.
//!
//! Its `fleet-dispatch store` op:
//! unlisted-projects -- <project>...     `<project> TAB <why>` for each one dispatch leaves out; exit 1 when a read fails

use super::op::Ops;
use super::sys;
use super::walk::Workers;
use crate::call::{emit, say, Call};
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
fn front_page(sheet: &str) -> Option<String> {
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
fn page_stage<'a>(page: &str, ladder: &[&'a str]) -> Option<&'a str> {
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
            if name.is_empty() || turned_off(&off, name) {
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

/// Each of `names` the walk leaves rows of out by the project's own gates, with why, in their order:
/// no lab project of DISPATCH_PROFILES, no lab stage, no repo mapped, no checkout here, or a draft,
/// which lists only its stage rollup rows and the rows under them. A failed read is an Err, never
/// "no lab stage" for a project that has one.
pub(super) fn unlisted_projects(names: &[&str]) -> Result<Vec<(String, String)>, String> {
    let stages = sys::var("LAB_STAGES").unwrap_or_default();
    let ladder: Vec<&str> = stages.split_whitespace().collect();
    if ladder.is_empty() {
        return Err("unlisted_projects: no lab stages (notes projects --stages)".into());
    }
    let profiles = sys::var("DISPATCH_PROFILES").unwrap_or_default();
    let mut why: Vec<(String, String)> = names
        .iter()
        .map(|n| {
            let w = format!("it is no lab project of profile {profiles} (notes projects)");
            (n.to_string(), w)
        })
        .collect();
    let map = project_map::Registry::from_path(&sys::map_path());
    for profile in profiles.split_whitespace() {
        let list = sys::read(&["notes", "--profile", profile, "projects"], None);
        if !list.ok() {
            return Err(format!(
                "unlisted_projects: notes --profile {profile} projects failed"
            ));
        }
        for l in list.out.lines() {
            let mut f = l.split('\t');
            let (name, sheet) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
            // one already listed in full by an earlier profile stays listed
            let Some(slot) = why.iter_mut().find(|(n, w)| n == name && !w.is_empty()) else {
                continue;
            };
            let page = front_page(sheet).ok_or_else(|| {
                format!("unlisted_projects: the lab stage of {name} could not be read")
            })?;
            let stage = page_stage(&page, &ladder);
            let repo = map.as_ref().and_then(|m| m.repo_path(name));
            slot.1 = match (stage, repo) {
                (None, _) => format!("it has no lab stage ({})", ladder.join(", ")),
                (_, None) => "its project map names no repo".to_string(),
                (_, Some(r)) if !Path::new(r).is_dir() => {
                    format!("no checkout of {r} on {}", crate::hosts::short_name())
                }
                (Some(s), _) if !dispatchable(s, &ladder) => format!(
                    "it is a draft (stage {s}): only its stage rollup rows and the rows under them dispatch"
                ),
                _ => String::new(),
            };
        }
    }
    why.retain(|(_, w)| !w.is_empty());
    Ok(why)
}

fn unlisted(c: &Call) -> Result<i32, String> {
    let names: Vec<&str> = c.words.iter().map(String::as_str).collect();
    match unlisted_projects(&names) {
        Ok(why) => {
            for (name, w) in why {
                emit(format!("{name}\t{w}"));
            }
            Ok(0)
        }
        Err(e) => {
            say(sys::TOOL, &e);
            Ok(1)
        }
    }
}

/// Whether `name` is on `off`, a whitespace list of the projects turned off.
pub(super) fn turned_off(off: &str, name: &str) -> bool {
    off.split_whitespace().any(|p| p == name)
}

pub(super) const OPS: &Ops = &[("unlisted-projects", &[], usize::MAX, unlisted)];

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
