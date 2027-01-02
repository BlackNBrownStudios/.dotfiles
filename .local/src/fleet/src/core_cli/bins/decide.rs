//! What a pass does about CI's build of a rev: use it, keep the binary on disk, wait for CI, or let cargo build. The
//! bash keeps the side effects (its lists of built tools, the announce, the waiter it detaches); each verb answers one
//! tab-separated line: an action word, a message, and for `ci-place` the state to hand back on the next call.
//!
//! `ci-place <checkout> <rev> <class> <state> <into> <stamp> <key> <member> <bin>...` (class staged|after; <member> is
//! empty for a hand-made crate, which CI never builds): `installed` (CI's build is in <into>, the stamp now says it is the
//! build at <key>), `kept` (this machine compiles nothing, or cannot have CI's build: the binary on disk stays), `wait`
//! (CI is still making it: the bash requests the pass that installs it) or `cargo` (build it here); exit 1 when it cannot
//! say. `ci-hold <checkout> <name> <branch> <head> <up> <failed file> [<state>]`: `broke` (<up> builds nowhere) or `hold`
//! (the checkout stays on its old head until CI's build of <up> is installable), else exit 1. <state> is the one
//! `ci-place` last handed back, so the two verbs of a pass agree on what CI was doing at the rev (no run open when the
//! build was placed stays no run; an open run stays the hold's reason).

use super::ci::{
    broke_names, broke_run, build_of, compiles_here, has, install_into, open_run, serves, Miss,
    NO_BUILD,
};
use super::targets::crates;
use super::{print_lines, short, usage};

/// Separates the fields of a state, which travels through a bash variable between calls.
const SEP: char = '\u{1f}';

/// What a pass has learned of one rev, so its other crates do not ask CI again: why CI has no build, and whether CI is
/// making it.
#[derive(Debug, Default, PartialEq)]
struct State {
    rev: String,
    missed: Option<String>,
    running: Option<Option<String>>,
}

impl State {
    fn decode(text: &str, rev: &str) -> State {
        let f: Vec<&str> = text.split(SEP).collect();
        if f.len() != 4 || f[0] != rev {
            return State {
                rev: rev.to_string(),
                ..State::default()
            };
        }
        State {
            rev: rev.to_string(),
            missed: (!f[1].is_empty()).then(|| f[1].to_string()),
            running: match f[2] {
                "0" => Some(None),
                "1" => Some(Some(f[3].to_string())),
                _ => None,
            },
        }
    }

    fn encode(&self) -> String {
        let (flag, why) = match &self.running {
            None => ("", ""),
            Some(None) => ("0", ""),
            Some(Some(w)) => ("1", w.as_str()),
        };
        [
            self.rev.as_str(),
            self.missed.as_deref().unwrap_or(""),
            flag,
            why,
        ]
        .join(&SEP.to_string())
    }
}

/// One line: the fields a tab apart.
fn say(action: &str, msg: &str, extra: &str) -> i32 {
    print_lines([format!("{action}\t{msg}\t{extra}")])
}

/// CI's build of `rev` with each of `bins` usable, or why not. A miss is remembered in `st`.
fn usable(
    checkout: &str,
    rev: &str,
    bins: &[&str],
    st: &mut State,
) -> Result<std::path::PathBuf, Miss> {
    let built = match &st.missed {
        Some(why) => Err((NO_BUILD, why.clone())),
        None => build_of(checkout, rev),
    };
    if let Err((NO_BUILD, why)) = &built {
        st.missed = Some(why.clone());
    }
    let dir = built?;
    has(&dir, bins)?;
    Ok(dir)
}

/// The run building `rev`, asked of gh once a rev.
fn building(checkout: &str, rev: &str, st: &mut State) -> Option<String> {
    st.running
        .get_or_insert_with(|| {
            open_run(checkout, rev).map(|id| format!("CI's run {id} is still building it"))
        })
        .clone()
}

fn place(a: &[&str]) -> i32 {
    let [checkout, rev, class, state, into, stamp, key, member, bins @ ..] = a else {
        return usage(
            "bins ci-place <checkout> <rev> <class> <state> <into> <stamp> <key> <member> <bin>...",
        );
    };
    let mut st = State::decode(state, rev);
    // An after crate builds minutes after the one before it, so a miss that one found is stale: razer-laptop's round of
    // 4c746910 missed at 15:29, CI's build landed at 15:34, and the round still compiled hub at 15:35 (2026-12-30, ar-12463).
    if *class == "after" {
        st.missed = None;
    }
    let names = bins.join(" ");
    let at = short(rev);
    let why = match usable(checkout, rev, bins, &mut st)
        .and_then(|dir| install_into(&dir, bins, into, stamp))
    {
        Ok(()) => {
            // The stamp a cargo success leaves (build_crate): these files are the build at this key, so a served crate CI put
            // in place reads current (served_preempt) and cargo does not build it again.
            // lossy: the stamp only saves a rebuild; without it the next run builds again
            let _ = std::fs::write(stamp, format!("{key} {names}\n"));
            return say("installed", "-", &st.encode());
        }
        Err((_, why)) => why,
    };
    let enc = st.encode();
    if !compiles_here() {
        return say("kept", &format!("~: {names} not updated to {at}, the binary on disk stays: {why}, and this machine compiles nothing"), &enc);
    }
    if !member.is_empty() {
        if let Some(run) = building(checkout, rev, &mut st) {
            return say("wait", &format!("~: {names} not updated to {at} yet, the binary on disk stays: {run}, so the pass ci_wake requests when it ends installs it"), &st.encode());
        }
    }
    say(
        "cargo",
        &format!("~: cargo builds {names} at {at}: {why}"),
        &st.encode(),
    )
}

/// The staged crates' bins of the workspace members, as the hold asks CI for.
fn member_bins(checkout: &str, rev: &str) -> Vec<String> {
    crates(checkout, rev, "staged")
        .into_iter()
        .filter(|(_, _, m)| !m.is_empty())
        .map(|(_, b, _)| b)
        .collect()
}

fn hold(a: &[&str]) -> i32 {
    let [checkout, name, branch, head, up, failed_file, rest @ ..] = a else {
        return usage(
            "bins ci-hold <checkout> <name> <branch> <head> <up> <failed file> [<state>]",
        );
    };
    if !serves() {
        return 1;
    }
    let members = member_bins(checkout, up);
    let refs: Vec<&str> = members.iter().map(String::as_str).collect();
    let failed = std::fs::read_to_string(failed_file).unwrap_or_default();
    let broke = broke_names(&refs, &failed, up);
    if !broke.is_empty() {
        if let Some(run) = broke_run(checkout, up) {
            return say(
                "broke",
                &format!("{name}: {} does not build ({}), here or on CI (CI's run {run} failed to build it), so {branch} stays at {} until a head that builds", short(up), broke.join(" "), short(head)),
                "-",
            );
        }
    }
    let bins: Vec<&str> = members.iter().flat_map(|b| b.split(' ')).collect();
    let mut st = State::decode(rest.first().copied().unwrap_or(""), up);
    let why = match usable(checkout, up, &bins, &mut st) {
        Ok(_) => return 1,
        Err((_, why)) => why,
    };
    if !compiles_here() {
        return say("hold", &why, "0");
    }
    // A machine that compiles records the hold (the bash writes its pid), so attach_rust runs no cargo on the old head
    // while CI builds the new one.
    match building(checkout, up, &mut st) {
        Some(run) => say("hold", &run, "1"),
        None => 1,
    }
}

pub(super) fn run(verb: &str, a: &[&str]) -> i32 {
    match verb {
        "ci-place" => place(a),
        _ => hold(a),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_from_ci_place_keeps_its_answer_for_the_hold() {
        let placed = State {
            rev: "abc".into(),
            missed: None,
            running: Some(None),
        };
        // no run open when the build was placed: the hold does not ask gh again (`building` returns the cached None)
        let mut st = State::decode(&placed.encode(), "abc");
        assert_eq!(st.running, Some(None));
        assert_eq!(building("/nonexistent", "abc", &mut st), None);
        let placed = State {
            running: Some(Some("CI's run 7 is still building it".into())),
            ..placed
        };
        let mut st = State::decode(&placed.encode(), "abc");
        assert_eq!(
            building("/nonexistent", "abc", &mut st).as_deref(),
            Some("CI's run 7 is still building it")
        );
    }

    #[test]
    fn a_state_round_trips_and_is_dropped_for_another_rev() {
        let st = State {
            rev: "abc".into(),
            missed: Some("CI has no build of it yet".into()),
            running: Some(Some("CI's run 7 is still building it".into())),
        };
        assert_eq!(State::decode(&st.encode(), "abc"), st);
        assert_eq!(
            State::decode(&st.encode(), "def"),
            State {
                rev: "def".into(),
                ..State::default()
            }
        );
        assert_eq!(State::decode("", "abc").rev, "abc");
        let none = State {
            rev: "abc".into(),
            missed: None,
            running: Some(None),
        };
        assert_eq!(State::decode(&none.encode(), "abc"), none);
    }
}
