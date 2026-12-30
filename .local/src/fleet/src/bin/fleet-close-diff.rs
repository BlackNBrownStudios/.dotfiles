//! fleet-close-diff: how fleet-sessions' close verdicts change between two builds over one state document. Its work: [`fleet::close_diff`].

fn main() {
    fleet::front::main_native("fleet-close-diff", fleet::close_diff::main)
}
