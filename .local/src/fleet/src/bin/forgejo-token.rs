//! forgejo-token: the Forgejo API token this machine uses (`fleet::forge::token_main`).

fn main() {
    fleet::front::main_native("forgejo-token", fleet::forge::token_main)
}
