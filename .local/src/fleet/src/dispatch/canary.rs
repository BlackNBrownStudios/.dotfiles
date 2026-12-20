//! `fleet-dispatch canary-close <slug> [--no-start <output>]`: a canary's item closed from its
//! fleet-bench score, its pane's last step (fleet-triage's canary-queue.sh, launch.sh) once the run
//! is scored. A verdict of pass or fail closes it ok or failed, so a model's failure is a finished
//! measurement, not a fault of the harness or instrument (the model did not fail it). A run that
//! ended outside the model (its profile's outside_ends: a provider fault, a refusal, a limit, a cut,
//! a timeout) is queued again with that end, filed unrated, so a later run scores the task. Once: an
//! item already queued again (first_started) closes on a second such end, whose score row reads not
//! run, so a task that always times out holds no slot for ever. A run with no score row stays open.
//! --no-start: `fleet-bench canary start` failed (a dirty tree, no base commit), so no run began; the
//! item closes cancelled with that output as its why, and the next canary top-up files the task again.

use super::runtypes::RunTypes;
use super::sys::{self, TOOL};
use crate::ask::sys::{run, Opt};
use crate::call::say;
use crate::queue::moveverbs::Ends;

const WHY_MAX: usize = 200; // mechanism: the bash's `cut -c1-200`, one line of a note

/// A failed start's output as one line: every run of newlines and blanks one blank, the ends
/// trimmed, at most WHY_MAX bytes cut at a character's edge.
fn one_line(out: &str) -> String {
    let words: Vec<&str> = out.split(['\n', ' ']).filter(|w| !w.is_empty()).collect();
    let s = words.join(" ");
    let mut end = s.len().min(WHY_MAX);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end().to_string()
}

pub fn canary_close_verb(args: &[String]) -> i32 {
    let Some(slug) = args.first().filter(|s| !s.is_empty()) else {
        say(TOOL, "canary-close: no item");
        return 2;
    };
    let raw = sys::read(&["agent-queue", "show", slug, "--json"], None);
    let it = (raw.ok() && !raw.out.is_empty())
        .then(|| crate::json::parse(&raw.out))
        .flatten();
    let Some(it) = it else {
        say(TOOL, &format!("canary-close: no queue item {slug}"));
        return 1;
    };
    if args.get(1).map(String::as_str) == Some("--no-start") {
        return no_start(slug, args.get(2).map_or("", String::as_str));
    }
    let or_dash = |k: &str| match it.at(k) {
        v if v.truthy() => super::shell_text(v),
        _ => "-".to_string(),
    };
    let (end, first) = (or_dash("end_reason"), or_dash("first_started"));
    let rt = match RunTypes::load(&sys::run_types()) {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    if first == "-" && rt.item_outside_end(&raw.out, &end) {
        return queue_again(slug, &end);
    }
    by_verdict(slug)
}

/// --no-start: the item closes cancelled, the start's output its why.
fn no_start(slug: &str, out: &str) -> i32 {
    let why = one_line(out);
    let why = if why.is_empty() {
        "it printed nothing".to_string()
    } else {
        why
    };
    let note = format!("canary start failed: {why}");
    let words = [
        "agent-queue",
        "move",
        slug,
        "done",
        "--status",
        "cancelled",
        "--why",
        &note,
    ];
    let rc = sys::quiet(&words);
    if rc == 0 {
        say(
            TOOL,
            &format!("canary-close: {slug}'s canary start failed, so it closes cancelled: {why}"),
        );
    }
    rc
}

/// A first run that ended outside the model: queued again with its end.
fn queue_again(slug: &str, end: &str) -> i32 {
    let Some(ends) = ends() else { return 1 };
    let mut words = vec!["agent-queue", "move", slug, "queued", "--end", end];
    // an UNRATED_ENDS end files itself unrated; a timeout names its cause
    if !ends.unrated_end(end) {
        words.extend(["--cause", end]);
    }
    let rc = sys::quiet(&words);
    if rc == 0 {
        say(
            TOOL,
            &format!(
                "canary-close: {slug}'s run ended outside the model ({end}), so it is queued again"
            ),
        );
    }
    rc
}

/// fleet-bench's verdict closes the item: fail as failed, any other as ok; no score leaves it open.
fn by_verdict(slug: &str) -> i32 {
    let v = run(&["fleet-bench", "canary", "verdict", slug], &Opt::default());
    if !v.ok() {
        say(
            TOOL,
            &format!("canary-close: {slug} has no score, so it stays open"),
        );
        return 1;
    }
    if v.out.trim_end_matches('\n') == "fail" {
        let why = format!("fleet-bench canary verdict {slug} reported fail");
        sys::shown(&[
            "agent-queue",
            "move",
            slug,
            "done",
            "--status",
            "failed",
            "--why",
            &why,
        ])
    } else {
        sys::shown(&["agent-queue", "move", slug, "done", "--status", "ok"])
    }
}

/// lib/end-reasons.conf, the one copy of the end lists, beside this checkout's bash.
fn ends() -> Option<Ends> {
    let p = crate::front::local().ok()?.join("lib/end-reasons.conf");
    match std::fs::read_to_string(&p) {
        Ok(t) => Some(Ends::parse(&t)),
        Err(e) => {
            say(
                TOOL,
                &format!("canary-close: cannot read {}: {e}", p.display()),
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_starts_output_is_one_trimmed_line() {
        assert_eq!(
            one_line("\n  dirty tree\n\nno base  \n"),
            "dirty tree no base"
        );
        assert_eq!(one_line(&"x".repeat(300)).len(), WHY_MAX);
        // a cut never splits a character
        assert_eq!(
            one_line(&format!("{}e\u{301}", "x".repeat(199))),
            "x".repeat(199) + "e"
        );
        // NEGATIVE CONTROL: nothing printed is nothing
        assert_eq!(one_line("\n\n"), "");
    }
}
