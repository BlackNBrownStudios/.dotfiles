//! fleet-sessions' reads of a session's background Bash tasks from its transcript: the command of
//! a Bash call (`bash_command`), the tasks no notification closed (`open_tasks`) and their output
//! files when the task is a gate or test (`open_outputs`), and a resume that killed one
//! (`resume_killed_gate`). They read Claude Code's own wording, so a reworded transcript reads no
//! task and the bucket falls back to transcript idle. Only the lines naming what is sought are
//! parsed: a transcript runs to 100 MB.

use super::facts::{lines, values};
use crate::ere::Ere;
use crate::json::{self, Value};
use agent_core::transcript::Commands;

/// The commands of the Bash calls among transcript values `vals` (with `id`, that call's only):
/// each call's `.input.command` when it is set.
fn bash_commands<'a>(vals: impl Iterator<Item = &'a Value>, id: Option<&str>) -> Vec<String> {
    vals.filter(|v| v.at("type").as_str() == Some("assistant"))
        .flat_map(|v| v.at("message").at("content").items())
        .filter(|c| {
            c.at("type").as_str() == Some("tool_use") && c.at("name").as_str() == Some("Bash")
        })
        .filter(|c| id.is_none_or(|id| c.at("id").as_str() == Some(id)))
        .map(|c| c.at("input").at("command"))
        .filter(|cmd| cmd.truthy())
        .map(Value::text)
        .collect()
}

/// The command of transcript `tx`'s Bash call with tool_use id `id`, or empty. Only the lines
/// naming the id are parsed, and the first that does not parse ends the read, as jq stops there.
pub fn bash_command(tx: &str, id: &str) -> String {
    let needle = format!("\"id\":\"{id}\"");
    let text: String = lines(tx)
        .filter(|l| l.contains(&needle))
        .map(|l| format!("{l}\n"))
        .collect();
    bash_commands(values(&text).iter(), Some(id)).join("\n")
}

/// `<kind> <text>` of the first `gate` or `test` line of agent-panel's time-use.conf (`conf`, its
/// text) whose text is in `cmd`; else `gate CI poll loop` for a loop its `poll` lines class a gate
/// (ar-11283: such a loop's own output is its progress); else None. A line is a kind word, then its
/// text with the blanks around it trimmed.
fn gate_text(cmd: &str, conf: &str) -> Option<String> {
    if cmd.is_empty() {
        return None;
    }
    lines(conf)
        .find_map(|l| {
            let l = l.trim_matches([' ', '\t']);
            let (kind, text) = l.split_once([' ', '\t']).unwrap_or((l, ""));
            let text = text.trim_matches([' ', '\t']);
            (matches!(kind, "gate" | "test") && !text.is_empty() && cmd.contains(text))
                .then(|| format!("{kind} {text}"))
        })
        .or_else(|| {
            (Commands::of(conf).class(cmd, None) == "gate").then(|| "gate CI poll loop".to_string())
        })
}

/// The first `<path>.output` after "Output is being written to: " in `s`, where the path holds no
/// quote or backslash: a background Bash's output file, as its tool result names it.
fn output_path(s: &str) -> Option<String> {
    const SAID: &str = "Output is being written to: ";
    s.match_indices(SAID).find_map(|(at, _)| {
        let rest = &s[at + SAID.len()..];
        let stop = rest.find(['"', '\\']).unwrap_or(rest.len());
        let (i, _) = rest.match_indices(".output").find(|(i, _)| *i >= 1)?;
        (i < stop).then(|| rest[..i + ".output".len()].to_string())
    })
}

/// `<tool_use id>, <output file>` of each background Bash task transcript `tx` started that no
/// `<task-notification>` closed, by first start. Claude writes a background Bash's output to that
/// file, so its mtime is the task's last line. A tool result's "Output is being written to:
/// <path>.output" (run_in_background, or a call moved to the background at its timeout) starts
/// one, the first naming a path counts; any line's `<output-file>` closes one.
pub fn open_tasks(tx: &str) -> Vec<(String, String)> {
    let files = Ere::new("<output-file>([^<]+)</output-file>");
    let mut started: Vec<(String, String)> = Vec::new();
    let mut closed = std::collections::HashSet::new();
    let picked = lines(tx)
        .filter(|l| l.contains("Output is being written to: ") || l.contains("<output-file>"));
    for v in picked.filter_map(json::parse) {
        if !matches!(v, Value::Obj(_)) {
            continue;
        }
        if v.at("type").as_str() == Some("user") {
            let results = v.at("message").at("content").items().iter();
            for t in results.filter(|t| t.at("type").as_str() == Some("tool_result")) {
                if let Some(p) = output_path(&t.at("content").text()) {
                    if !started.iter().any(|(_, q)| *q == p) {
                        started.push((t.at("tool_use_id").text(), p));
                    }
                }
            }
        }
        let line = v.to_json();
        let mut at = 0;
        while let Some(m) = files.captures(&line[at..]) {
            let ((_, end), Some((a, b))) = (m[0].unwrap_or((0, line.len() - at)), m[1]) else {
                break;
            };
            closed.insert(line[at + a..at + b].to_string());
            at += end.max(1);
        }
    }
    started.retain(|(_, p)| !closed.contains(p));
    started
}

/// The output file of each open background Bash task of `tx` (`open_tasks`) whose command is a
/// gate or test of time-use conf text `conf` (`gate_text`); a dev server or poll loop beside a hung
/// gate is not the gate (ar-1334 review).
pub fn open_outputs(tx: &str, conf: &str) -> Vec<String> {
    open_tasks(tx)
        .into_iter()
        .filter(|(id, _)| gate_text(&bash_command(tx, id), conf).is_some())
        .map(|(_, p)| p)
        .collect()
}

/// One resume notice of a transcript: its line number (1-based), its minute and the tool_use ids
/// of the background shells it says were killed.
struct Notice {
    n: usize,
    at: String,
    ids: Vec<String>,
}

/// The resume notices of `tx`: a user line whose text says background shells did not finish
/// before the previous session ended, with status stopped (Claude Code's `<task-notification>`,
/// written as the resumed claude starts).
fn notices(tx: &str) -> Vec<Notice> {
    let said =
        Ere::new("[Bb]ackground shell commands? didn.t finish before the previous session ended");
    let ids = Ere::new("<tool-use-id>([^<]+)</tool-use-id>");
    let mut out = Vec::new();
    for (i, l) in lines(tx).enumerate() {
        if !l.contains("finish before the previous session ended") {
            continue;
        }
        let Some(v) = json::parse(l).filter(|v| v.at("type").as_str() == Some("user")) else {
            continue;
        };
        let c = match v.at("message").at("content") {
            Value::Str(s) => s.clone(),
            Value::Arr(a) => a
                .iter()
                .map(|x| x.or("text", &Value::Str(String::new())).text())
                .collect::<Vec<_>>()
                .join(" "),
            _ => continue,
        };
        if !c.contains("<status>stopped</status>") || !said.is_match(&c) {
            continue;
        }
        let at = match v.or("timestamp", &Value::Null) {
            Value::Null => "-".to_string(),
            Value::Str(s) => s.chars().take(16).collect(),
            _ => continue,
        };
        let mut found = Vec::new();
        let mut rest = c.as_str();
        while let Some(m) = ids.captures(rest) {
            let ((_, end), Some((a, b))) = (m[0].unwrap_or((0, rest.len())), m[1]) else {
                break;
            };
            found.extend(rest[a..b].split_whitespace().map(str::to_string));
            rest = &rest[end.max(1)..];
        }
        out.push(Notice {
            n: i + 1,
            at,
            ids: found,
        });
    }
    out
}

/// `(<kind> <text>, <minute>)` when the newest resume notice of `tx` that killed a background Bash
/// call that was a gate or test (`gate_text` over `conf`) has no gate or test Bash call after it;
/// else None. Any later gate or test counts, not only the killed one's text: a session that went
/// on to gate or land another way is past it (ar-1902 review). The notice wakes no turn: 2026-11-12
/// a planned reboot took the lab tmux server down, restore reopened its conversations with no
/// prompt, and four sessions that had each lost a gate-and-land sat idle until they read STALLED
/// (ar-1902).
pub fn resume_killed_gate(tx: &str, conf: &str) -> Option<(String, String)> {
    let all: Vec<&str> = lines(tx).collect();
    for notice in notices(tx).into_iter().rev() {
        for id in &notice.ids {
            let Some(g) = gate_text(&bash_command(tx, id), conf) else {
                continue;
            };
            let later: String = all[notice.n.min(all.len())..]
                .iter()
                .filter(|l| l.contains("\"name\":\"Bash\""))
                .map(|l| format!("{l}\n"))
                .collect();
            let cmds = bash_commands(values(&later).iter(), None).join("\n");
            return gate_text(&cmds, conf).is_none().then_some((g, notice.at));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONF: &str = "# kinds\nbuild cargo build\ngate  gh pr checks \ntest bats\n";

    fn call(id: &str, cmd: &str) -> String {
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"Bash\",\"input\":{{\"command\":\"{cmd}\"}}}}]}}}}\n"
        )
    }

    fn started(id: &str, path: &str) -> String {
        format!(
            "{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"content\":\"Command running in background. Output is being written to: {path}\"}}]}}}}\n"
        )
    }

    #[test]
    fn bash_command_reads_the_call_with_that_id() {
        let tx = call("t1", "bats x") + &call("t2", "ls");
        assert_eq!(bash_command(&tx, "t1"), "bats x");
        assert_eq!(bash_command(&tx, "t9"), "");
    }

    #[test]
    fn gate_text_reads_gate_and_test_lines_only() {
        assert_eq!(
            gate_text("gh pr checks 4 --watch", CONF).as_deref(),
            Some("gate gh pr checks")
        );
        assert_eq!(
            gate_text("bats tests/x.bats", CONF).as_deref(),
            Some("test bats")
        );
        assert_eq!(gate_text("cargo build", CONF), None);
        let conf = "poll /commits/ /status\n";
        let poll = "while true; do curl -s $API/commits/abc/status; sleep 30; done";
        assert_eq!(gate_text(poll, conf).as_deref(), Some("gate CI poll loop"));
        assert_eq!(gate_text("curl -s $API/commits/abc/status", conf), None);
        assert_eq!(gate_text("", CONF), None);
    }

    #[test]
    fn open_tasks_drops_a_task_its_notification_closed() {
        let tx = started("t1", "/tmp/a.output")
            + &started("t2", "/tmp/b.output")
            + &started("t3", "/tmp/a.output")
            + "{\"type\":\"user\",\"message\":{\"content\":\"<task-notification><output-file>/tmp/b.output</output-file></task-notification>\"}}\n"
            + "not json <output-file>/tmp/a.output</output-file>\n";
        assert_eq!(
            open_tasks(&tx),
            vec![("t1".to_string(), "/tmp/a.output".to_string())]
        );
        assert_eq!(output_path("Output is being written to: .output"), None);
        assert_eq!(output_path("Output is being written to: a\"b.output"), None);
    }

    #[test]
    fn open_outputs_keeps_gate_and_test_tasks() {
        let tx = call("t1", "bats x")
            + &started("t1", "/o/1.output")
            + &call("t2", "npm run dev")
            + &started("t2", "/o/2.output");
        assert_eq!(open_outputs(&tx, CONF), vec!["/o/1.output".to_string()]);
    }

    #[test]
    fn resume_killed_gate_wants_no_gate_after_the_notice() {
        let notice = "{\"type\":\"user\",\"timestamp\":\"2026-11-12T07:43:10.000Z\",\"message\":{\"content\":\"<task-notification><tool-use-id>t1</tool-use-id><status>stopped</status>Background shell command didn't finish before the previous session ended</task-notification>\"}}\n";
        let tx = call("t1", "gh pr checks 9 --watch") + notice;
        let got = resume_killed_gate(&tx, CONF);
        assert_eq!(
            got,
            Some((
                "gate gh pr checks".to_string(),
                "2026-11-12T07:43".to_string()
            ))
        );
        assert_eq!(
            resume_killed_gate(&(tx.clone() + &call("t5", "bats y")), CONF),
            None
        );
        assert_eq!(
            resume_killed_gate(&(tx + &call("t5", "ls")), CONF).map(|g| g.0),
            Some("gate gh pr checks".to_string())
        );
        assert_eq!(resume_killed_gate(&(call("t1", "ls") + notice), CONF), None);
    }

    /// common.bash killed_gate_transcript: a session a reboot stopped mid-gate with `cmd` running in
    /// the background, then resumed (a killed notice, then the resume's stopped notice).
    fn killed_gate(cmd: &str) -> String {
        format!(
            "{{\"type\":\"assistant\",\"timestamp\":\"2026-11-12T15:32:18.206Z\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"toolu_g\",\"name\":\"Bash\",\"input\":{{\"command\":{},\"run_in_background\":true}}}}]}}}}\n",
            json::quote(cmd)
        ) + concat!(
            r#"{"type":"user","timestamp":"2026-11-12T15:32:18.900Z","message":{"content":[{"type":"tool_result","tool_use_id":"toolu_g","content":"Command running in background with ID: bsf8othhu. Output is being written to: /tmp/claude-1000/x/tasks/bsf8othhu.output"}]}}"#,
            "\n",
            r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-11-12T15:40:56.082Z","content":"<task-notification>\n<task-id>bsf8othhu</task-id>\n<tool-use-id>toolu_g</tool-use-id>\n<status>killed</status>\n<summary>Background command was stopped</summary>\n</task-notification>"}"#,
            "\n",
            r#"{"type":"queue-operation","operation":"enqueue","timestamp":"2026-11-12T15:43:34.340Z","content":"<task-notification>\n<task-id>bsf8othhu</task-id>\n<tool-use-id>toolu_g</tool-use-id>\n<status>stopped</status>\n<summary>Background shell command didn't finish before the previous session ended</summary>\n</task-notification>"}"#,
            "\n",
            r#"{"type":"user","timestamp":"2026-11-12T15:43:34.357Z","origin":{"kind":"task-notification"},"message":{"role":"user","content":"<task-notification>\n<task-id>bsf8othhu</task-id>\n<tool-use-id>toolu_g</tool-use-id>\n<status>stopped</status>\n<summary>Background shell command didn't finish before the previous session ended</summary>\n<note>No completion record was found for it in the previous session.</note>\n</task-notification>"}}"#,
            "\n"
        )
    }

    #[test]
    fn resume_killed_gate_names_the_newest_notices_first_killed_gate_or_test_until_any_gate_runs() {
        // ar-1902, by the shipped conf. The row it makes: fleet_sessions_waits.bats "a resume that
        // killed its background gate is STALLED with its own fact until the gate runs again".
        let conf = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../.config/agent-panel/time-use.conf"
        ))
        .unwrap();
        let at = |g: &str| Some((g.to_string(), "2026-11-12T15:43".to_string()));
        let run = killed_gate("scripts/test/run.sh --filter Playground.PlayTests.OutfitsPlayTests");
        assert_eq!(
            resume_killed_gate(&run, &conf),
            at("test scripts/test/run.sh")
        );
        // two shells in one notice: a dev server first, then a train wait
        let two = concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_s","name":"Bash","input":{"command":"pnpm dev"}},{"type":"tool_use","id":"toolu_w","name":"Bash","input":{"command":"gh-run-wait 4321"}}]}}"#,
            "\n",
            r#"{"type":"user","timestamp":"2026-11-12T15:43:35.000Z","message":{"content":"<task-notification>\n<task-id>a</task-id>\n<tool-use-id>toolu_s</tool-use-id>\n<task-id>b</task-id>\n<tool-use-id>toolu_w</tool-use-id>\n<status>stopped</status>\n<summary>2 Background shell commands didn't finish before the previous session ended</summary>\n</task-notification>"}}"#,
            "\n"
        );
        assert_eq!(resume_killed_gate(two, &conf), at("gate gh-run-wait"));
        assert_eq!(resume_killed_gate("", &conf), None);
        // any later gate or test clears it (the session landed another way), and a newer notice that
        // killed no gate leaves the older one standing (ar-1902 review)
        let gate = killed_gate(
            "scripts/test/gate-and-land.sh --item ucp-634 > Logs/gate-and-land.out 2>&1",
        );
        assert_eq!(
            resume_killed_gate(
                &(gate.clone() + &call("toolu_l", "agent-land 12 --item ucp-634")),
                &conf
            ),
            None
        );
        let newer = gate
            + &call("toolu_x", "sleep 600")
            + r#"{"type":"user","timestamp":"2026-11-13T09:00:00.000Z","message":{"content":"<task-notification>\n<tool-use-id>toolu_x</tool-use-id>\n<status>stopped</status>\n<summary>Background shell command didn't finish before the previous session ended</summary>\n</task-notification>"}}"#
            + "\n";
        assert_eq!(
            resume_killed_gate(&newer, &conf),
            at("gate gate-and-land.sh")
        );
    }
}
