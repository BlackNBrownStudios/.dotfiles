# An ask with a check is answered once the check passes

An ask that only waits on a machine is refused, exit 2, by `post` and by `agent-ask check` (`.local/src/fleet/src/ask/heldwait.rs`): a question or gate that asks to resume, retry, land or push the asker's own work once a hold lifts, a PR merges, a CI run ends or another row lands. The refusal prints the command that sends the item back to wait there, and dispatch starts it again when the wait ends:

- a PR's merge: the gate tag `pr/<owner>/<repo>/<N>`
- a green build of main: the gate tag `ci/<owner>/<repo>/<workflow file>/<sha>`
- another row's work, or a file it puts on main: the gate tag `after/<row id>`
- a hold: back in the queue behind that hold

An ask that needs a person posts whatever its check reads: a physical act, a credential, an approval, a setting or a real choice. Its first option names that act (`fix`, `merge`, `ship`), or its question says "you". Why: the human answered ask XQIhlH on 2026-12-31 that the queue should wait for a merge or a build (ar-13254). A machine wait the refusal does not know still posts and is listed to the human; add its shape to `heldwait.rs`.

An ask that waits on an act (a login, a key restored, a host back) can carry the proof that the act is done: `check:`, a command that exits 0 once it is, run on the ask's `host:`. `post --check '<cmd>'` gives it one (one line, run with `bash -c`) and refuses the ask while the check already passes here: rerun the step that failed, and if it still fails, find the real cause.

`agent-ask check <id> '<cmd>'` gives a pending ask one later, from the machine it should run on. On an ask with no options it answers at once when it passes: the asker that finds the act done gives that proof, never only a `recommend` why, which is a claim no pass re-runs. On an ask with options a command that passes already is refused, exit 2, as `post` refuses it, and the ask stays pending as it was: the pick is the human's, and the asker's is `agent-ask recommend`.

Each fleet-state pass, `assume-due` runs every pending ask's check on its host (here, or a roster worker through `fleet-host-run`, `AGENT_ASK_CHECK_TIMEOUT` seconds) and, once it passes, answers it as the judge (rule `check`) with its recommendation when it has options and one, else "done: ...", which delivers to every waiting session and releases the queue items held on it. `sweep` does the same, parked asks included.

A failing or unreachable check leaves the wait pending for the next pass. An approval, an audit, a human-only ask, an ask whose answer would not release every item held on it, or one at the human floor (it names the judge's own authority, or its answer could take the human's own work off the queue) stays with the human; `expire` never closes an ask with a check.

An ask that says gh is signed out (a question asking for `gh auth login` or saying gh or GitHub is signed out, logged out or lost its login, or a `<host>/gh:auth` blocker) gets the check `gh auth status --hostname github.com --active` with no flag.

Why: on 2026-11-17 gh was back by 16:30, but asks filed at 17:00, 17:02 and 18:18 said it was still signed out, and 4 waited 6h on the human; on 2026-12-03 ask Rc359I's why said razer ssh worked since 12-02 14:20, and the high H2 item held on it waited for the human until 12-03 10:36 (ar-7494). Test: `tests/integ/agent_ask/agent_ask_blockers.bats`.

Only its check passing or the human answers an ask with a check, so it holds as a gate: the judge still scores it, but no live verdict, armed wait or standing order answers it (`delay::live_answer`) and no verdict joins it to another ask. An action verdict may still route it to the human's sheet, which is the human's own act. Why: on 2026-12-11 ask AZxnPM's check exited 1 and the judge answered it at post, so the gate meant to park pmp-366 read clear (ar-9091). Tests: `the_live_answer_is_the_recommendation_or_the_judges_text_in_a_live_cell` in `.local/src/fleet/src/ask/delay.rs`, and `tests/integ/agent_ask/agent_ask_live.bats`.
