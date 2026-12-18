//! fleet-forge: the CLI over agent-core's Forgejo client, the one copy of its rules. The bash libs
//! call it (`fleet_forge` in origin-repo.sh); there is no bash tool behind it, so `--version` says
//! `bash none`. Its verbs: [`fleet::forge`].

fn main() {
    fleet::front::main_native("fleet-forge", fleet::forge::run)
}
