//! fleet-presence: is the human at a machine of the fleet? Its code: [`fleet::presence`].

fn main() {
    fleet::front::main_native("fleet-presence", fleet::presence::run)
}
