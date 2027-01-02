//! The prose of the models section (`fleet-bench models`, the scorecard's "## Models"): what each
//! column says and how it is counted. The numbers it names (the windows, the unrated ends) are
//! passed in, so the text never drifts from the setting.

pub(super) fn intro(days: i64) -> String {
    format!(
        r#"Queue items finished in the last {days} days by the model and run type they started on (the run-type profile of the item's harness, in `.config/fleet-dispatch/run-types.json`; unprofiled is a harness no profile takes), joined to their sessions' outcomes; redo is model-lane's runs on that pairing that were put back in the queue (`model-lane report`), less the runs `model-lane void` voided. Each item is counted by the `outcome` agent-queue stamped at its close: Landed is done ok with a PR; No PR is done ok with no PR on a kind whose exit is a PR; Unrated is an item whose verdict says nothing of the model (a check or doc kind that opened no PR, an end outside the model); Rate is Landed over Landed, No PR and Failed; Returned are items sent back to their board row to wait on an ask, a hold or a gate (cancelled, `end_reason: returned`): a workflow wait, in no Done, Rate or Failed. Source says what a cost is: list is an estimate at list price, not money paid; gateway is dollars metered at the LiteLLM gateway; mixed holds both. Per PR counts only PRs with a known cost. CI red is red CI runs per landed PR with a `pr-ci` row, first pass the share of those green first time. Points are percent points of the pairing's sources' weekly windows its landed items' sessions used (`fleet-bench sources`), per PR with a known share. Counts, not a winner: pairings ran different tasks."#,
        days = days
    )
}

pub(super) fn class_note() -> String {
    r#"Class is kind/size of the item's roadmap row, stamped on its sessions' outcome rows by `agentctl-session-outcomes`; unclassed is an item none of whose sessions carries one (a row written before the stamp, or no row). Redo is model-lane's and has no class, so it is left out."#.to_string()
}

pub(super) fn role_note() -> String {
    r#"Role is the system the item's board row is scoped to (`fix(ci)` is ci), stamped on its sessions' outcome rows by `agentctl-session-outcomes`, else the role `model-lane log --role` recorded on its run (a subagent's agent type, a runner's conf); _unscoped is an item with neither. Redo counts the runs of that role: a run of an item in the window takes the item's role, any other the role it logged. Each subagent run of the window counts under its agent type, from its session's outcome row alone (a `model-lane log` line that names an agent type rates its run and adds none), so a run shows once `agentctl-session-outcomes` has observed the session, and not when split by class too; its cost is in that session's, so a row of only subagent runs has none. A runner is a role of its own, its conf name. Runs adds its calls in the window from this machine's ledger, and from other machines' outcome rows, which name a runner only for a headless session the nightly writer's own ledger holds, so some of their calls are missing. Cost adds the priced calls; Per PR leaves them out. A call inside an item's session (ask-resume) is in that item's Cost too, so rows do not add to a total."#.to_string()
}

pub(super) fn scorecard_note() -> String {
    r#"Harness is the one the item ran on (`.harness`, else `.agent`); Account is the account its own sessions spent the most tokens on, from their outcome rows (`unrecorded` when none names one, as agy and opencode rows do). Each row is that harness's parity scorecard against claude's on the same columns: Ends counts the done items by `end_reason` (a clean close has none); Tokens and Errors per item are the means of the items whose own sessions' outcome rows record them (hard errors: API errors, denials and tool errors), with that n; Tested is the share of items whose own sessions ran a test, with its Wilson 95% interval."#.to_string()
}

pub(super) fn lane_note() -> String {
    r#"Lane is the model-lane lane the item's run logged under (the run its `lane_run=` names); unrouted is an item that started with none."#.to_string()
}

pub(super) fn factory_note() -> String {
    r#"Factory is the hash of the factory definition the item's last start ran on (its `factory:` stamp, `agent_core::factory::hash`; `kblab factory show <project>` prints a project's current one), so a row is one version of the definition; unstamped is an item started before the stamp, or on a definition that did not load. Redo is model-lane's and has no item, so it is left out."#.to_string()
}

pub(super) fn unrated_note(unrated: &str) -> String {
    format!(
        r#"An item that ended for a cause outside the model (`end_reason` {unrated}: a quota end, a provider failure, a kill) is Unrated: in Done, not in Rate or Failed. A canary item (`from: canary`) is an eval, not work: it is in the Canary column and in no other count of the row but Cost, so Done, Landed and Rate are real work only. First attempt is the share of items whose first rated run, on any pairing, was this one's and approved (a trainee diff the review rejected is a miss for its harness, and no first success for the Claude run that lands the row after); runs in lane eval are left out. Redo counts model-lane runs, not items, so a canary run outside lane eval still shows there. Cost and Points count only the sessions the pairing ran itself, never the Claude reviewer's or lander's, and Cost reads - when none of them has a price (agy publishes none)."#,
        unrated = unrated
    )
}

pub(super) fn interval_note() -> String {
    r#"Rate and First pass show their Wilson 95% interval and n (rated items; PRs whose CI ran a gate), so a rate on a few items reads as the range it is; CI red is a mean count per PR, so it shows its n (PRs with a `pr-ci` row) and no interval."#.to_string()
}

pub(super) fn escaped_note(esc: i64) -> String {
    format!(
        r#"Escaped per landed is the quality after merge, charged to the pairing that wrote the PR, over the landed items of the last {esc} days: of those one of whose PRs a session-outcomes row read merged once its revert window had passed (n), the share with a PR later reverted, or rewritten by a fix that names it (session-outcomes' verified `rework`), with its Wilson 95% interval. It is a floor: a fix that names no PR, a revert pushed without a PR, or a repo with no clone is unseen, an item landed in the last week is not judged yet, and a fix named after the first week shows once session-outcomes re-reads the row at 30 days."#,
        esc = esc
    )
}
