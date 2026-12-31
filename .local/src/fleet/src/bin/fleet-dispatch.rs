//! fleet-dispatch's front, native whole: `--version`, then dispatch::verbs::main, which routes `store` (the ops,
//! each in its dispatch module's OPS table, routed by dispatch::cli) and every verb (dispatch::verbs::VERBS).

fn main() {
    fleet::front::main_native("fleet-dispatch", fleet::dispatch::verbs::main)
}
