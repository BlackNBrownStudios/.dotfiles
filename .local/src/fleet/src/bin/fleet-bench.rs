//! fleet-bench's front. `--version` and `store` (the readers core.sh calls) are native, and so are
//! the verbs `bench::verbs` lists (canary, findings, flow, health, loop, respond, vs, waits) and
//! `bench::native` lists (queue, requests, sources, sizes, startup, churn, inflow); every other verb is
//! the bash entry's, exec'd with the same arguments, so the bash tool runs exactly as it did when the
//! link pointed at it.

fn main() {
    let verbs: Vec<_> = fleet::bench::verbs::VERBS
        .iter()
        .chain(fleet::bench::native::VERBS)
        .copied()
        .collect();
    fleet::front::main_with("fleet-bench", fleet::bench::cli::run, &verbs)
}
