//! skill-deploy's entry: native in fleet::deploy.
fn main() {
    fleet::front::main_native("skill-deploy", fleet::deploy::skills::cli)
}
