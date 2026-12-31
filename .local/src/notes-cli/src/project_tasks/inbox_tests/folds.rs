//! A session's follow-up folds into the open fault row of its parent that it repeats (ar-11817).

use super::*;

/// The board under the standing epic sc-1 before the trio: two fix rows on other faults.
const TASKS: &str = "- [ ] epic(dispatch): dispatch to standard <!-- id:sc-1 -->\n\
- [ ] fix(dispatch): hand off a long merge-queue wait in fleet/src/land/queue.rs #size/s #of/sc-1 <!-- id:sc-2 -->\n\
- [ ] fix(dispatch): cancel guards derive who() from agent_core::caller in fleet-store/src/queue/setverbs.rs #size/s #of/sc-1 <!-- id:sc-3 -->\n";

/// The session lines of 2026-12-22 behind ar-11414, its three joins, ar-11416 and ar-11419, as
/// they sat in the Inbox (owner tags aside, so they file on the human lane the vault holds).
const FIRST: &str = "#from/ar-10945 fix(agentctl): reload removes the timer of every runner whose conf it could not read; on 2026-12-22 12:09 the pull of the one Cargo workspace (#6691) left agent-core unbuilt, reload skipped all 38 confs as invalid and removed 26 timers (dispatch, shepherd and gc among them) for about 7 minutes; a conf that exists but fails its read keeps its timer, and a missing agent-core refuses the reload, with a bats test #size/s #high";
const JOINS: [&str; 3] = [
    "#from/fleet-crate-fn-pick-p2 fix(agentctl): reload keeps the timer of a conf it could not load: with agent-core missing, reload --if-stale skipped all 38 confs as invalid and then removed every agentctl timer as an orphan (cmd_reload, 2026-12-22 12:10 on hp-victus after #6691 moved the target dir); the orphan sweep takes only a timer whose conf is gone, with a test #size/s",
    "#from/knob-cut-p8 fix(agentctl): reload deletes the timer of a conf it could not read (.local/bin/agentctl:1336): on razer-laptop 2026-12-22 12:17 PST agent-core was missing during the #6691 build, reload loaded 0 agents with 38 errors and removed 26 timers as orphans; a timer whose conf file still exists is kept, with a bats case #size/s",
    "#from/ar-10948 fix(agentctl): reload keeps the timer of a conf it could not read, exits non-zero #size/s #why/runtime-fault #high",
];
const SECOND: &str = "#from/plesa-wlak-me-through-expressive-p268 fix(agentctl): reload keeps the timer of a runner whose conf exists but did not load; on 2026-12-22 agent-core was missing after #6691 moved the build target, so reload loaded 0 of 38 confs and removed 26 live timers on razer-laptop and hp-victus (orphan loop in .local/bin/agentctl cmd_reload; done when a bats case with an unreadable agent-core removes no timer and reload exits non-zero) #size/s";
const THIRD: &str = "#from/d70c88e9 fix(agentctl): reload keeps a timer whose conf failed to load, and exits non-zero when every conf fails #size/s #why/runtime-fault #high: cmd_reload's orphan sweep (.local/bin/agentctl) removes any timer not in configured_oneshots, and a conf that errors in load_agent never gets there. 2026-12-22, .dotfiles#6691 rollout: agent-core was missing while its first build ran, so 'loaded 0 agent(s), 38 error(s)' removed all 26 timers on the workstation and on hp-victus, exit 0. Check: a bats case with agent-core missing from PATH keeps every timer file; a conf that is gone still loses its timer";

/// The rows triage wrote for them: one title each, three wordings of one fault.
const ROWS: [&str; 3] = [
    "fix(dispatch): reload keeps the timer of a conf it could not read #size/s #of/sc-1 #high",
    "fix(dispatch): .local/bin/agentctl reload keeps timers of unloaded runners #size/s #of/sc-1 #high",
    "fix(dispatch): agentctl reload keeps timers whose conf failed to load (.local/bin/agentctl) #size/s #of/sc-1 #high",
];

fn open_children(s: &str) -> Vec<String> {
    s.lines()
        .filter(|l| md::is_open_task(l) && l.contains("#of/sc-1"))
        .map(str::to_string)
        .collect()
}

/// File the Inbox line holding `words` of the vault `v` as `how` says; its exit code.
fn file_line(v: &Vault, words: &str, how: &Filing) -> i32 {
    let pick = Pick::new(words, false).unwrap();
    file(&v.p, &v.log, "scratch", &pick, how).unwrap()
}

/// The detail lines under the row `id` of the sheet `s`, one string.
fn details_of(s: &str, id: &str) -> String {
    let lines: Vec<&str> = s.lines().collect();
    let at = lines
        .iter()
        .position(|l| md::row_id(l).as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no {id} in {s}"));
    md::row_details(&lines, at).join("\n")
}

#[test]
fn the_ar_11414_trio_files_one_row_with_the_other_two_as_detail_lines() {
    let inbox: String = std::iter::once(FIRST)
        .chain(JOINS)
        .chain([SECOND, THIRD])
        .map(|t| format!("- {t}\n"))
        .collect();
    let v = vault("fault-fold", &inbox, TASKS);
    assert_eq!(file_line(&v, "for about 7 minutes", &rows(&[ROWS[0]])), 0);
    // The vault's project has no id code, so the row takes the id it would have on a board.
    let s = v.read();
    let row = open_children(&s)
        .into_iter()
        .find(|l| l.contains("reload keeps the timer"))
        .unwrap_or_else(|| panic!("no row filed:\n{s}"));
    let tagged = row.replacen("<!-- ", "<!-- id:sc-4 ", 1);
    assert_ne!(tagged, row, "the filed row carries a marker comment:\n{s}");
    fs::write(v.sheet(), s.replace(&row, &tagged)).unwrap();
    let id = "sc-4".to_string();
    // The joins triage's model made that day (`--dup`): the row as it read when ar-11416 came.
    let dup = Filing {
        how: How::Dup(id.clone()),
        ..rows(&[])
    };
    for w in [
        "reload --if-stale",
        "agentctl:1336",
        "could not read, exits",
    ] {
        assert_eq!(file_line(&v, w, &dup), 0);
    }
    // ar-11416 and ar-11419 in turn, each as its own row: both fold into the one row.
    assert_eq!(file_line(&v, "unreadable agent-core", &rows(&[ROWS[1]])), 0);
    assert_eq!(file_line(&v, "configured_oneshots", &rows(&[ROWS[2]])), 0);
    let s = v.read();
    assert_eq!(
        open_children(&s).len(),
        3,
        "sc-2, sc-3 and the one fault row:\n{s}"
    );
    let under = details_of(&s, &id);
    for w in [
        "unreadable agent-core removes no timer",
        "configured_oneshots",
    ] {
        assert!(under.contains(w), "{w} is a detail line of {id}:\n{s}");
    }
    let inbox = s.split("## Tasks").next().unwrap();
    assert!(!inbox.contains("#from/"), "{s}");
}

/// An Inbox line of `text`.
fn line(text: &str) -> sheet::InboxLine {
    sheet::InboxLine {
        line: 1,
        raw: format!("- {text}"),
        text: text.to_string(),
        details: Vec::new(),
        last: 1,
    }
}

/// The board as ar-11416 found it: the fault row under sc-1 with a join naming cmd_reload.
fn board() -> String {
    format!(
        "## Tasks\n{TASKS}- [ ] {} <!-- id:sc-4 -->\n\x20 was: {FIRST}\n\x20 was: {}\n",
        ROWS[0], JOINS[0]
    )
}

#[test]
fn a_fold_needs_a_session_line_a_fault_row_its_parent_and_a_shared_name() {
    let b = board();
    let fold = |text: &str, row: &str| fault_fold(&b, &[row.to_string()], &line(text));
    assert_eq!(fold(SECOND, ROWS[1]).as_deref(), Some("sc-4"));
    // NEGATIVE CONTROLS: each guard alone keeps the row its own.
    let unsessioned = SECOND.replace("#from/plesa-wlak-me-through-expressive-p268 ", "");
    assert_eq!(
        fold(&unsessioned, ROWS[1]),
        None,
        "no #from/ item: no session"
    );
    let unit = SECOND.replace("plesa-wlak-me-through-expressive-p268", "sync@home.service");
    assert_eq!(fold(&unit, ROWS[1]), None, "a unit's line is no session's");
    let caused = format!("{SECOND} <!-- cause:runner:gc origin:fleet-bench -->");
    assert_eq!(
        fault_fold(
            &b,
            &[ROWS[1].to_string()],
            &sheet::InboxLine {
                raw: format!("- {caused}"),
                ..line(&caused)
            }
        ),
        None,
        "a caused line is its writer's to dedupe"
    );
    let feat = ROWS[1].replace("fix(dispatch)", "feat(dispatch)");
    assert_eq!(fold(SECOND, &feat), None, "a feature is no fault");
    assert_eq!(
        fold(SECOND, &ROWS[1].replace("sc-1", "sc-9")),
        None,
        "another parent"
    );
    assert_eq!(
        fold(SECOND, &ROWS[1].replace(" #of/sc-1", "")),
        None,
        "no parent"
    );
    let unnamed = SECOND.replace(".local/bin/agentctl cmd_reload", "the reload code");
    assert_eq!(fold(&unnamed, ROWS[1]), None, "names no file the row names");
    let own = SECOND.replace("plesa-wlak-me-through-expressive-p268", "ar-10945");
    assert_eq!(
        fold(&own, ROWS[1]),
        None,
        "the row's own session wrote both"
    );
    let other = "#from/ar-777 fix(agentctl): cmd_reload prints its summary to stderr twice #size/s";
    let row = "fix(dispatch): agentctl reload prints its summary twice #size/s #of/sc-1 #high";
    assert_eq!(fold(other, row), None, "another fault in the same function");
    let two = [ROWS[1].to_string(), ROWS[2].to_string()];
    assert_eq!(
        fault_fold(&b, &two, &line(SECOND)),
        None,
        "a split files its rows"
    );
}

#[test]
fn code_names_are_the_files_and_identifiers_a_line_names() {
    let names = code_names(
        "cmd_reload's sweep (.local/bin/agentctl:1336) in queue.rs, not e.g. agent-core, read/write, and/or, v0.5.1 #of/sc-1",
    );
    let want: Words = ["cmd_reload", "local/bin/agentctl", "agentctl", "queue.rs"]
        .into_iter()
        .map(str::to_string)
        .collect();
    assert_eq!(names, want);
}

#[test]
fn a_line_filed_as_written_never_folds() {
    let b = board();
    // NEGATIVE CONTROL: a line filed as written joins with no `was:` line, so it never folds.
    let typed = format!("{SECOND} #of/sc-1");
    let as_is = How::Rows {
        texts: Vec::new(),
        to: None,
        details: Vec::new(),
    };
    assert_eq!(dup_target(&as_is, true, None, &b, &line(&typed), &[]), None);
    let as_rows = How::Rows {
        texts: vec![ROWS[1].to_string()],
        to: None,
        details: Vec::new(),
    };
    assert_eq!(
        dup_target(&as_rows, false, None, &b, &line(&typed), &[]).as_deref(),
        Some("sc-4"),
        "the same line given a title folds"
    );
    let own = ["sc-4".to_string()];
    assert_eq!(
        dup_target(&as_rows, false, None, &b, &line(&typed), &own),
        None,
        "never into the row its own session works"
    );
}
