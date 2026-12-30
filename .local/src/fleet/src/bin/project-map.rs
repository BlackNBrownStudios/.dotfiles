//! project-map: add a project to the registry, and list the forge each checkout lands on. There is
//! no bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::pmap`].

fn main() {
    fleet::front::main_native("project-map", fleet::pmap::run)
}
