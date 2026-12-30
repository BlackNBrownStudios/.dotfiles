//! agentctl-wave-roll: cut each project's version when its owner says it shipped ([`fleet::wave_roll::cli`]).

fn main() {
    fleet::front::main_native("agentctl-wave-roll", fleet::wave_roll::cli)
}
