# An ask with a check is answered once the check passes

A machine wait is a question or gate that its check will answer, so it asks no person (`agent-core::asks::Ask::machine_wait`). Needs you, Decisions and their pager leave it out while its check keeps running, and the board shows it as planned.

These stay with the human, check or not: an approval, an audit, a setting change, an ask the judge sent to them, a physical act or a credential (a check on one only observes that it is done), and an ask the check could not settle even once it passes. The due pass finds that last kind and writes the reason on the ask as `check_left:`, dropping the line when it no longer holds.

A machine wait is late once it has waited longer than the p99 of the asks their check has settled. The due pass marks it `check_late: true`; it is then stuck on the board and back in Needs you, since its check may be wrong and never pass. With no settled ask to measure, none is late.

On a board row, anything only a person clears (their answer, a secret, a hold they set) is shown before a machine wait. A session with a dialog open is listed for that dialog whatever checks its asks carry.

An ask that waits on an act (a login, a key restored, a host back) can carry the proof that the act is done: `check:`, a command that exits 0 once it is, run on the ask's `host:`. `post --check '<cmd>'` gives it one (one line, run with `bash -c`) and refuses the ask while the check already passes here: rerun the step that failed, and if it still fails, find the real cause. `agent-ask check <id> '<cmd>'` gives a pending ask one later, from the machine it should run on, and answers it at once when it passes: the asker that finds the act done gives that proof, never only a `recommend` why, which is a claim no pass re-runs.

Each fleet-state pass, `assume-due` runs every pending ask's check on its host (here, or a roster worker through `fleet-host-run`, `AGENT_ASK_CHECK_TIMEOUT` seconds) and, once it passes, answers it as the judge (rule `check`) with its recommendation when it has options and one, else "done: ...", which delivers to every waiting session and releases the queue items held on it. `sweep` does the same, parked asks included.

A failing or unreachable check leaves the wait pending for the next pass. An approval, an audit, a human-only ask, an ask whose answer would not release every item held on it, or one at the human floor (it names the judge's own authority, or its answer could take the human's own work off the queue) stays with the human; `expire` never closes an ask with a check.

An ask that says gh is signed out (a question asking for `gh auth login` or saying gh or GitHub is signed out, logged out or lost its login, or a `<host>/gh:auth` blocker) gets the check `gh auth status --hostname github.com --active` with no flag.

Why: on 2026-11-17 gh was back by 16:30, but asks filed at 17:00, 17:02 and 18:18 said it was still signed out, and 4 waited 6h on the human; on 2026-12-03 ask Rc359I's why said razer ssh worked since 12-02 14:20, and the high H2 item held on it waited for the human until 12-03 10:36 (ar-7494). Test: `tests/integ/agent_ask/agent_ask_blockers.bats`.

Only its check passing or the human answers an ask with a check, so it holds as a gate: the judge still scores it, but no live verdict, armed wait or standing order answers it (`delay::live_answer`) and no verdict joins it to another ask. An action verdict may still route it to the human's sheet, which is the human's own act. Why: on 2026-12-11 ask AZxnPM's check exited 1 and the judge answered it at post, so the gate meant to park pmp-366 read clear (ar-9091). Tests: `the_live_answer_is_the_recommendation_or_the_judges_text_in_a_live_cell` in `.local/src/fleet/src/ask/delay.rs`, and `tests/integ/agent_ask/agent_ask_live.bats`.
