//! research-pick: native, no bash behind it (fleet::research).

fn main() {
    fleet::front::main_native("research-pick", fleet::research::run)
}
