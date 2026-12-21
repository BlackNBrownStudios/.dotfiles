//! release-state's front. `--version` and the verbs in release_state::VERBS (provenance, changelog,
//! released, merged) are native; every other call (refresh, show, check) is the bash entry's, exec'd
//! with the same arguments.

fn main() {
    fleet::front::main_with(
        "release-state",
        fleet::release_state::store,
        fleet::release_state::VERBS,
    )
}
