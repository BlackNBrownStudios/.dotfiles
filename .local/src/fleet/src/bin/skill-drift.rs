//! skill-drift: checks the skill corpus and the docs against the systems they describe. There is no
//! bash tool behind it, so `--version` says `bash none`. Its verbs: [`fleet::skill_drift`].

fn main() {
    fleet::front::main_native("skill-drift", fleet::skill_drift::run)
}
