//! The human floor: why an ask is the human's by rule, whoever else could answer it. Two rules: the
//! ask names the judge's own reach (the policy's "Judge authority" list,
//! [`crate::judge::floor_hit`]), which the judge never rules on, or its answer could take work the human
//! asked for off the queue (`agent-queue human-work`). An ask that carries `set:` is the human's
//! too, since only their answer applies it.

use super::sys::{self, Env};
use crate::child::{self, Opt};
use agent_core::asks::Ask;
use std::path::Path;

/// Why an ask whose question and options read `text` is the human's by rule, worded to follow
/// "the ask"; `None` when it is not. Given its file, an answer (any, when `answer` is none or
/// empty) that could take the human's work off the queue is one too.
pub(crate) fn human_floor(
    env: &Env,
    text: &str,
    file: Option<&Path>,
    answer: Option<&str>,
) -> Option<String> {
    let policy = env.ctx.conf("PROMPT", "");
    if let Some(hit) = crate::judge::floor_hit(&policy, text, &["Judge authority"]) {
        return Some(format!("names {hit}, the judge's own authority"));
    }
    file.and_then(|f| human_cancel(env, f, answer))
        .map(|items| format!("could take {items} off the queue, work the human asked for"))
}

/// The queue items the human asked for that the ask in `file`, once answered (given `answer`, that
/// answer), could take off the queue, comma-joined; `None` on none. Its resume cancels, drops or
/// board-less returns one, or it offers a cancel or drop option naming one and the answer is one
/// (`agent-queue human-work`). A queue that cannot be read fails toward the human whatever the
/// answer: an ask whose resume runs agent-queue or that offers cancel or drop is held. Why: the
/// judge answered PVqj0D, whose resume cancelled hc-820, a row the human requested (ar-5962); keep,
/// park or return drops nothing, so the judge and agents give those.
pub(crate) fn human_cancel(env: &Env, file: &Path, answer: Option<&str>) -> Option<String> {
    cancel_by(env.ctx.s("AGENT_ASK_QUEUE_CMD"), &env.root, file, answer)
}

/// `human_cancel` asking `queue_cmd` about the asks under `root`.
fn cancel_by(queue_cmd: &str, root: &Path, file: &Path, answer: Option<&str>) -> Option<String> {
    let ask = Ask::read(file).unwrap_or_default();
    let mut more = vec!["human-work", ask.get("id")];
    if let Some(a) = answer.filter(|a| !a.is_empty()) {
        more.extend(["--answer", a]);
    }
    let root = root.to_string_lossy();
    let r = child::run(
        &sys::with(queue_cmd, &more),
        &Opt {
            quiet: true,
            env: &[("AGENT_ASK_ROOT", &root)],
            ..Opt::default()
        },
    );
    if r.ok() {
        let hits = r.lines().join(", ");
        return (!hits.is_empty()).then_some(hits);
    }
    let text = std::fs::read_to_string(file).unwrap_or_default();
    unreadable_queue_floor(&text).then(|| "an item on a queue agent-ask could not read".into())
}

/// Whether an ask's text holds work a queue read must clear first: a resume that runs agent-queue,
/// or a cancel or drop option.
fn unreadable_queue_floor(text: &str) -> bool {
    text.lines().any(|l| {
        l.strip_prefix("resume: ")
            .is_some_and(|r| r.contains("agent-queue"))
            || l.strip_prefix("options: ")
                .is_some_and(|o| o.split('|').any(|x| x == "cancel" || x == "drop"))
    })
}

/// Why only the human answers an ask that carries `set:`, worded to follow "the ask"; `None` on
/// none. Only the human's own answer applies its setting (answer.rs `setting`), so an answer of
/// the judge's, an agent's or a standing order's would close it with nothing applied, and the
/// asker would ask again: YGMLab was answered and AlNjOu asked the same (ar-8181).
pub(crate) fn sets_words(ask: &Ask) -> Option<String> {
    let s = ask.get("set");
    if s.replace('|', "").is_empty() {
        return None;
    }
    let mut keys: Vec<&str> = s
        .split('|')
        .filter_map(|kv| kv.split_once('=').map(|(k, _)| k))
        .collect();
    keys.sort_unstable();
    keys.dedup();
    Some(format!(
        "sets {} on its answer, which only the human gives",
        keys.join(", ")
    ))
}

/// `sets_words` of the ask in `file`.
pub(crate) fn sets_words_of(file: &Path) -> Option<String> {
    sets_words(&Ask::read(file).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(text: &str) -> Ask {
        let s = fleet_base::test_util::Scratch::new("floor");
        let f = s.0.join("a.md");
        fleet_base::test_util::write(&f, text);
        Ask::read(&f).unwrap()
    }

    #[test]
    fn a_set_names_each_key_once_in_order() {
        let a = ask("id: A\nset: b.X=1|a.Y=2|b.X=3\n");
        assert_eq!(
            sets_words(&a).as_deref(),
            Some("sets a.Y, b.X on its answer, which only the human gives")
        );
        assert_eq!(sets_words(&ask("id: A\nset: ||\n")), None);
        assert_eq!(sets_words(&ask("id: A\n")), None);
    }

    #[test]
    fn the_human_cancel_names_the_items_the_queue_says_and_holds_when_it_cannot_read() {
        use fleet_base::test_util::{logging_stub, stub_last_call};
        let s = fleet_base::test_util::Scratch::new("cancel");
        let f = s.0.join("demo/H1.md");
        fleet_base::test_util::write(&f, "id: H1\noptions: keep|go\n");
        let go = |cmd: &str, ans| cancel_by(cmd, &s.0, &f, ans);
        let q = logging_stub(&s.0, 0, "hc-820\nhc-821\n");
        assert_eq!(go(&q, None).as_deref(), Some("hc-820, hc-821"));
        assert_eq!(stub_last_call(&s.0), "human-work H1");
        go(&q, Some("keep"));
        assert_eq!(
            stub_last_call(&s.0),
            "human-work H1 --answer keep",
            "asked about that answer"
        );
        assert_eq!(go(&logging_stub(&s.0, 0, ""), None), None);
        // The queue cannot be read: the ask's own lines decide, failing toward the human.
        let dead = logging_stub(&s.0, 1, "");
        assert_eq!(go(&dead, None), None);
        for line in [
            "resume: agent-queue drop hc-820",
            "options: cancel|keep",
            "options: keep|drop",
            "options: a|drop|b",
        ] {
            fleet_base::test_util::write(&f, &format!("id: H1\n{line}\n"));
            assert_eq!(
                go(&dead, None).as_deref(),
                Some("an item on a queue agent-ask could not read"),
                "{line}"
            );
        }
        fleet_base::test_util::write(
            &f,
            "id: H1\noptions: dropped|keep\nnote: agent-queue drop\n",
        );
        assert_eq!(go(&dead, None), None);
    }

    #[test]
    fn an_unread_queue_holds_an_ask_that_drops_or_runs_the_queue() {
        assert!(unreadable_queue_floor("id: A\noptions: keep|drop\n"));
        assert!(unreadable_queue_floor("options: cancel\n"));
        assert!(unreadable_queue_floor("resume: run: agent-queue drop x\n"));
        assert!(!unreadable_queue_floor("options: keep|undrop|dropped\n"));
        assert!(!unreadable_queue_floor(
            "question: drop it?\noptions: yes|no\n"
        ));
    }

    #[test]
    fn an_answer_that_drops_the_humans_work_names_every_item() {
        use fleet_base::test_util::{calls::Script, write, Scratch};
        let s = Scratch::new("human-cancel");
        let f = s.0.join("asks/demo/A1.md");
        write(&f, "id: A1\nproject: demo\nstatus: pending\n");
        let env = Env::for_test(s.0.join("asks"), &[("AGENT_ASK_QUEUE_CMD", "aq")]);
        let sh = Script::new();
        sh.ok("aq human-work A1 --answer drop", "hc-1\nhc-2\n");
        sh.ok("aq human-work A1 --answer keep", "");
        assert_eq!(
            human_cancel(&env, &f, Some("drop")).as_deref(),
            Some("hc-1, hc-2")
        );
        assert_eq!(human_cancel(&env, &f, Some("keep")), None);
    }
}
