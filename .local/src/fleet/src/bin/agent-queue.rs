//! agent-queue's front. `--version`, `store` (the store core the bash wrappers call), `add`
//! (src/queue/add.rs), the read verbs `mine`, `ask-holds` and `lock-miss` (src/queue/reads.rs) and
//! `human-work` (src/queue/humanwork.rs), the read verbs `list`, `next`, `show` and `dropped` (src/queue/lists.rs), `stats` (src/queue/stats.rs), `mix`, `admission`, `overlaps` and `owner-check` (src/queue/tallies.rs), the set verbs `comment`, `bump`, `attribute`, `credit-of` and
//! `grant-names` (src/queue/setverbs.rs), `set` and `link` (src/queue/setlink.rs) and `place`, `edit` and `rehome` (src/queue/rowverbs.rs), `move` (src/queue/moveverbs.rs), `cancel`, `drop` and `drop-evidence` (src/queue/cancelverbs.rs), `return` and `reclose` (src/queue/returnverbs.rs), `settle-after` (src/queue/settleafter.rs), `claim`, `requeue` and `handoff` (src/queue/handverbs.rs), `reopen` and `start` (src/queue/reopen.rs) and `plan-drift` (src/queue/plandrift.rs) are native; every other verb is the bash entry's, exec'd with the same arguments, so the bash tool runs
//! exactly as it did when the link pointed at it.

fn main() {
    fleet::front::main_with(
        "agent-queue",
        fleet::queue::cli::run,
        &[
            ("add", fleet::queue::add::verb),
            ("plan-drift", fleet::queue::plandrift::plan_drift),
            ("mine", fleet::queue::reads::mine),
            ("list", fleet::queue::lists::list),
            ("next", fleet::queue::lists::next),
            ("show", fleet::queue::lists::show),
            ("stats", fleet::queue::stats::stats),
            ("mix", fleet::queue::tallies::mix),
            ("admission", fleet::queue::tallies::admission),
            ("overlaps", fleet::queue::tallies::overlaps),
            ("owner-check", fleet::queue::tallies::owner_check),
            ("ask-holds", fleet::queue::reads::ask_holds),
            ("lock-miss", fleet::queue::reads::lock_miss),
            ("human-work", fleet::queue::humanwork::human_work),
            ("comment", fleet::queue::setverbs::comment),
            ("bump", fleet::queue::setverbs::bump),
            ("attribute", fleet::queue::setverbs::attribute),
            ("credit-of", fleet::queue::setverbs::credit_of),
            ("grant-names", fleet::queue::setverbs::grant_names),
            ("place", fleet::queue::rowverbs::place),
            ("dropped", fleet::queue::lists::dropped),
            ("edit", fleet::queue::rowverbs::edit),
            ("rehome", fleet::queue::rowverbs::rehome),
            ("move", fleet::queue::moveverbs::move_),
            ("cancel", fleet::queue::cancelverbs::cancel),
            ("drop", fleet::queue::cancelverbs::drop),
            ("return", fleet::queue::returnverbs::return_),
            ("reclose", fleet::queue::returnverbs::reclose),
            ("settle-after", fleet::queue::settleafter::settle_after),
            ("drop-evidence", fleet::queue::cancelverbs::drop_evidence),
            ("claim", fleet::queue::handverbs::claim),
            ("requeue", fleet::queue::handverbs::requeue),
            ("handoff", fleet::queue::handverbs::handoff),
            ("set", fleet::queue::setlink::set),
            ("link", fleet::queue::setlink::link),
            ("reopen", fleet::queue::reopen::reopen),
            ("start", fleet::queue::reopen::start),
        ],
    )
}
