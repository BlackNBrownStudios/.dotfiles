//! fleet-host-run: one command on a fleet worker, or here when it names this machine
//! ([`fleet::host_ssh::cli`]).

fn main() {
    fleet::front::main_native("fleet-host-run", fleet::host_ssh::cli)
}
