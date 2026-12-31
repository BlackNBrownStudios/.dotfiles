//! session-snapshot: spin the fleet down before a reboot and back up after. Its code: [`fleet::session_snapshot`].

fn main() {
    fleet::front::main_native("session-snapshot", fleet::session_snapshot::run)
}
