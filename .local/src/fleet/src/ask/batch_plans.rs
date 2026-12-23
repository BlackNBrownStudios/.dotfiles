//! The unqueued plans the daily Decisions batch lists after its asks (`agent-ask batch`), and the lines
//! the briefing prints of them.

use super::sys::Env;
use fleet_base::clock;

/// The id column of a batch row that is a plan, not an ask (an ask's id is six characters).
pub const ID: &str = "plan";

/// The batch's plan rows, `<day> TAB plan TAB project TAB TAB text`: the oldest plans approved before
/// the cutover that nothing has queued, which only the human files or drops. A failed read is a row
/// that says so, never a day with no plans.
pub fn rows(env: &Env, today: &str) -> String {
    let n = env.ctx.n("AGENT_ASK_BATCH_PLANS", 5).max(0) as usize;
    let Some(plans) = crate::planlinks::oldest_old(n) else {
        return format!(
            "{today}\t{ID}\t\t\tThe unqueued plans could not be read: run fleet-bench chain.\n"
        );
    };
    let home = agent_core::session::home().display().to_string();
    plans
        .iter()
        .map(|p| {
            let age = agent_core::fmt::age(env.now() - p.approved);
            let text = line(&p.plan, &p.project, &age, &home);
            format!("{today}\t{ID}\t{}\t\t{text}\n", p.project)
        })
        .collect()
}

/// One plan's line, with the command that files it and the edit that drops it. The path is never
/// cut, since the command is pasted.
fn line(plan: &str, project: &str, age: &str, home: &str) -> String {
    let path = plan
        .strip_prefix(home)
        .filter(|rest| rest.starts_with('/'))
        .map_or_else(|| plan.to_string(), |rest| format!("~{rest}"));
    // Without --project the command files the phases under the directory it is pasted in.
    let project = match project {
        "" => String::new(),
        p => format!(" --project {p}"),
    };
    format!(
        "File this plan: kblab item plan {path}{project} (or drop it: mark its phases - [-]; {age})."
    )
}

/// The plan lines of today's batch, for the briefing's Decisions; none when today's is not cut.
pub fn today(env: &Env) -> Vec<String> {
    let text = std::fs::read_to_string(env.ctx.s("AGENT_ASK_BATCH")).unwrap_or_default();
    of_day(&text, &clock::local_day(env.now()))
}

fn of_day(batch: &str, today: &str) -> Vec<String> {
    batch
        .lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.splitn(5, '\t').collect();
            (c.len() == 5 && c[0] == today && c[1] == ID).then(|| c[4].to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_line_carries_its_file_verb_and_its_drop_verb() {
        assert_eq!(
            line("/home/k/.claude/plans/a-b.md", "demo", "29d", "/home/k"),
            "File this plan: kblab item plan ~/.claude/plans/a-b.md --project demo (or drop it: mark its phases - [-]; 29d)."
        );
        // a path outside the home, and one that only starts with its letters, stay whole
        assert!(line("/home/kb/p.md", "", "3d", "/home/k").contains("item plan /home/kb/p.md ("));
        assert!(line("/p.md", "", "3d", "/home/k").ends_with("; 3d)."));
    }

    #[test]
    fn the_briefing_takes_only_todays_plan_rows() {
        let batch = "2026-12-22\tabc123\tdemo\tyes\tShip it?\n2026-12-22\tplan\tdemo\t\tFile a.\n";
        assert_eq!(of_day(batch, "2026-12-22"), ["File a."]);
        assert!(of_day(batch, "2026-12-23").is_empty());
        assert!(of_day("", "2026-12-22").is_empty());
    }
}
