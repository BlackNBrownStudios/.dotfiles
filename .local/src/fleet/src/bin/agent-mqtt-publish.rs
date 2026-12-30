//! agent-mqtt-publish: native, no bash behind it (fleet::mqtt).

fn main() {
    fleet::front::main_native("agent-mqtt-publish", fleet::mqtt::run)
}
