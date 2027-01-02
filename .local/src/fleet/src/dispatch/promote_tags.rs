//! What promote reads out of a row's words alone: its task and title, the tags its item takes, and
//! the days a `needs:` line asks it to wait past a merge. Pure text; promote.rs reads the rest.

use super::board::strip_box;
use super::suggest::Keys;
use crate::ask::scope::TAG as WORKFLOW_SCOPE;
use fleet_base::ere::Ere;
use fleet_store::board_keys::{kpi_board, BOARD_TAGS_ERE};

/// Each row hashtag that gives its item a tag. `#requested` puts the item in the requested class
/// (classes.json); `#needs/cluster` routes it to the machine with the cluster login and rbw; the other
/// needs: tags go the same way. An add writes each needs: tag on the row it files, so a row inboxed through
/// the outbox keeps it (ar-9651).
const ROW_TAGS: [(&str, &str); 4] = [
    ("requested", "requested"),
    ("needs/cluster", "needs:cluster"),
    ("needs/workflow-scope", WORKFLOW_SCOPE),
    ("needs/fleet-ssh", "needs:fleet-ssh"),
];

/// `text` past its leading #tags, nothing cut from one that is only tags.
fn untagged(text: &str) -> &str {
    let tags = Ere::new(BOARD_TAGS_ERE).group(text, 0);
    match &text[tags.len()..] {
        "" => text,
        rest => rest,
    }
}

/// The task promote gives a row's item: the row's words, its checkbox and leading #tags cut, so a row
/// filed as `#from/fleet-bench check(alert): ...` gives an item whose title starts with its key, which
/// brief.rs's cause_line and triage/asks.rs red_family and family.rs kind read.
pub(super) fn row_task(text: &str) -> String {
    untagged(strip_box(text)).to_string()
}

/// The row's words as its item's title: no checkbox, id comment or #tags.
pub(super) fn title_of(line: &str) -> String {
    let t = Ere::new("<!--[^>]*-->").replace(strip_box(line), "", true);
    let t = Ere::new("(^| )#[A-Za-z0-9_/:.-]+").replace(&t, "", true);
    t.trim_matches(' ').to_string()
}

/// The words of a row ahead of its id comment, whose tags are not the row's.
pub(super) fn words_of(line: &str) -> &str {
    line.split("<!--").next().unwrap_or("")
}

/// The row's hashtags, `#` off, in its order.
pub(super) fn hashtags(line: &str) -> Vec<String> {
    Ere::new("(^|[[:space:]])#[A-Za-z0-9_./-]+")
        .each(words_of(line))
        .iter()
        .map(|t| t.trim_start().trim_start_matches('#').to_string())
        .collect()
}

/// `tag` on the end of a tag list, once.
pub(super) fn add_tag(tags: &mut String, tag: &str) {
    if !tags.split(' ').any(|t| t == tag) {
        push_tag(tags, tag);
    }
}

/// `tag` on the end of a tag list.
pub(super) fn push_tag(tags: &mut String, tag: &str) {
    if !tags.is_empty() {
        tags.push(' ');
    }
    tags.push_str(tag);
}

/// The item's tags: `tags`, then each the row's hashtags give (ROW_TAGS). A `check(alert): ` row is a `red
/// alert` item and a watch row triage keyed (Keys::red, on its board) a `red watch` one, whichever path promotes it, for
/// every red rule reads the tag: alert rows promoted by a fill sat behind later plain items for hours
/// (ar-8873), and a watch item with no tag closed ok unprobed, so triage reopened its row (ar-13060). A
/// task that names .github/workflows may push a workflow change, which GitHub refuses from a gh token with
/// no workflow scope, so its item carries that need from its first start (ar-9120 started on a host that
/// could not push tests.yml, ar-9127).
pub(super) fn row_item_tags(project: &str, tags: &str, line: &str, task: &str) -> String {
    let mut out = tags.to_string();
    let words = words_of(line);
    for (row, item) in ROW_TAGS {
        if words
            .split_whitespace()
            .any(|w| w.strip_prefix('#') == Some(row))
        {
            add_tag(&mut out, item);
        }
    }
    let key = untagged(strip_box(words));
    let kind = if key.starts_with("check(alert): ") {
        Some("alert")
    } else {
        (project == kpi_board() && Keys::new().red(key)).then_some("watch")
    };
    if let Some(kind) = kind {
        add_tag(&mut out, "red");
        add_tag(&mut out, kind);
    }
    if task.contains(".github/workflows") {
        add_tag(&mut out, WORKFLOW_SCOPE);
    }
    out
}

/// The days a `needs:` line of the details asks to wait past a merge (`needs: ... start no sooner than 2
/// days after its merge`); None when no such line asks.
pub(super) fn bake_days(details: &str) -> Option<i64> {
    let needs = Ere::icase("^[[:space:]]*(- )?needs:");
    let days = Ere::icase("([0-9]+) days? after [^.;]*merge");
    details
        .lines()
        .filter(|l| needs.is_match(l))
        .find_map(|l| days.group(l, 1).parse().ok())
}

/// The row's `#at/` tag for the minute `t` falls in, rounded up so it never clears before the wait is over.
pub(super) fn at_tag(t: i64) -> String {
    let m = fleet_base::clock::local_minute(t + 59);
    let (day, time) = m.split_once('T').unwrap_or((&m, ""));
    format!("at/{day}/{}", time.replace(':', ""))
}

/// The item's body: the task's first line, the row's brief, then the rest of the task. A brief the task
/// already carries (a `--brief` from the row) is not repeated.
pub(super) fn with_brief(task: &str, brief: &str) -> String {
    if brief.is_empty() || task.contains(brief) {
        return task.to_string();
    }
    match task.split_once('\n') {
        Some((first, rest)) => format!("{first}\n{brief}\n{rest}"),
        None => format!("{task}\n{brief}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_store::board_keys::KPI_BOARD;

    #[test]
    fn a_task_and_a_title_start_with_the_rows_key() {
        assert_eq!(
            row_task("- [ ] #from/fleet-bench #high check(alert): x-stuck #low"),
            "check(alert): x-stuck #low"
        );
        assert_eq!(row_task("fix(app): y"), "fix(app): y");
        // NEGATIVE CONTROL: a row of only tags keeps them, promote needs a task
        assert_eq!(row_task("- [ ] #a #b "), "#a #b ");
        assert_eq!(
            title_of("- [/] #high fix(app): the C# port #of/ar-1 <!-- id:ar-2 -->"),
            "fix(app): the C# port"
        );
        // The title opens with its type, which the check(alert) readers test for (ar-9021).
        assert_eq!(
            title_of(
                "- [ ] #agent #from/fleet-bench check(alert): x firing #high <!-- id:ar-3 -->"
            ),
            "check(alert): x firing"
        );
    }

    #[test]
    fn item_tags_come_from_the_rows_words_once_each_never_its_comment() {
        let t = |tags, line| row_item_tags(KPI_BOARD, tags, line, "");
        assert_eq!(
            t("x", "- [ ] a #requested #needs/cluster #needs/fleet-ssh"),
            "x requested needs:cluster needs:fleet-ssh"
        );
        assert_eq!(t("requested", "- [ ] a #requested"), "requested");
        assert_eq!(t("", "- [ ] a <!-- #requested id:a-1 -->"), "");
        assert_eq!(t("", "- [ ] a #requested/x #needs/cluster-y"), "");
    }

    #[test]
    fn an_alert_row_is_a_red_alert_item_and_a_workflow_task_needs_the_scope() {
        let alert = "- [ ] #from/fleet-bench check(alert): x-stuck";
        assert_eq!(row_item_tags(KPI_BOARD, "", alert, ""), "red alert");
        assert_eq!(row_item_tags(KPI_BOARD, "alert", alert, ""), "alert red");
        assert_eq!(
            row_item_tags(KPI_BOARD, "", "- [ ] fix the check(alert): words", ""),
            ""
        );
        let wf = "edit .github/workflows/tests.yml";
        assert_eq!(row_item_tags(KPI_BOARD, "", "- [ ] a", wf), WORKFLOW_SCOPE);
        assert_eq!(
            row_item_tags(KPI_BOARD, WORKFLOW_SCOPE, "- [ ] a", wf),
            WORKFLOW_SCOPE
        );
    }

    #[test]
    fn a_watch_row_in_either_shape_is_a_red_watch_item() {
        for row in [
            "- [ ] #from/fleet-bench check(watch): chain-x tripped since 2026-12-31 #high",
            "- [/] check(watch): chain-x errored since 2026-12-31",
            "- [ ] fix(ci): main-green flipped red 2026-12-31",
        ] {
            assert_eq!(row_item_tags(KPI_BOARD, "", row, ""), "red watch", "{row}");
        }
        let taken = "- [ ] check(watch): chain-x tripped since 2026-12-31";
        assert_eq!(
            row_item_tags(KPI_BOARD, "red watch cause:1", taken, ""),
            "red watch cause:1"
        );
        // NEGATIVE CONTROL: a hand-filed row is no watch's red, nor is one that only mentions a key
        for other in [
            "- [ ] check(watch): close or raise the low watch rows",
            "- [ ] fix(bench): the check(watch): chain-x tripped since row",
        ] {
            assert_eq!(row_item_tags(KPI_BOARD, "", other, ""), "", "{other}");
        }
        // nor is one on a board triage does not file on: a close refuses while its watch cannot be rechecked
        assert_eq!(row_item_tags("game", "", taken, ""), "");
    }

    #[test]
    fn hashtags_are_the_words_before_the_comment() {
        assert_eq!(
            hashtags("- [ ] #high a #after/ar-1 b#no <!-- #x id:a-1 -->"),
            ["high", "after/ar-1"]
        );
    }

    #[test]
    fn a_needs_line_gives_its_days_past_the_merge() {
        assert_eq!(
            bake_days("goal: x\n- needs: no sooner than 08 days after its merge"),
            Some(8)
        );
        assert_eq!(bake_days("Needs: 1 day after #5 merged"), Some(1));
        // NEGATIVE CONTROL: another line, another clause, no merge
        assert_eq!(bake_days("goal: 2 days after its merge"), None);
        assert_eq!(bake_days("needs: 2 days after x; the merge"), None);
        assert_eq!(bake_days(""), None);
    }

    #[test]
    fn an_at_tag_rounds_up_to_the_minute() {
        let t = fleet_base::clock::local_epoch("2026-12-02T10:00").unwrap();
        assert_eq!(at_tag(t), "at/2026-12-02/1000");
        assert_eq!(at_tag(t + 1), "at/2026-12-02/1001");
    }

    #[test]
    fn the_brief_goes_under_the_first_line_unless_the_task_has_it() {
        assert_eq!(with_brief("a", "goal: g"), "a\ngoal: g");
        assert_eq!(with_brief("a\nrest", "goal: g"), "a\ngoal: g\nrest");
        assert_eq!(with_brief("a\ngoal: g", "goal: g"), "a\ngoal: g");
        assert_eq!(with_brief("a", ""), "a");
    }
}
