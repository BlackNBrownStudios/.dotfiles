//! wind-down: arm and fire a session's own teardown at its next Stop. Its code: [`fleet::wind_down`].

fn main() {
    fleet::front::main_native("wind-down", fleet::wind_down::run)
}
