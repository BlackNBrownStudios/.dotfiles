//! quarantine-expiry: note on each owner row a quarantine that ends soon, all Rust
//! ([`fleet::quarantine_expiry::cli`]).

fn main() {
    fleet::front::main_native("quarantine-expiry", fleet::quarantine_expiry::cli)
}
