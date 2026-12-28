//! agent-land: `--version`, `store <op>` (what one agent-land asks of another over ssh, and what
//! its tests read) and the landing itself.

fn main() {
    fleet::front::main_native("agent-land", fleet::land::cli::main)
}
