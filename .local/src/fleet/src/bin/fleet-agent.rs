//! fleet-agent: run the fleet-agent image on this box (up, down, status, shell). There is no bash tool behind
//! it, so `--version` says `bash none`. Its code: [`fleet::fleet_agent`].

fn main() {
    fleet::front::main_native("fleet-agent", fleet::fleet_agent::main)
}
