//! `run-types item-mode FILE`: the first mode matched by the item on stdin.
use crate::runtypes::RunTypes;
pub(super) fn run(args: &[String]) -> i32 {
    let [verb, file] = args else {
        return super::usage("run-types item-mode FILE");
    };
    if verb != "item-mode" {
        return super::usage("run-types item-mode FILE");
    }
    match RunTypes::load(file) {
        Ok(rt) => super::print_lines(rt.item_mode(&crate::call::stdin()).map(str::to_string)),
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}
