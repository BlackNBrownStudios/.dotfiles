//! gh: the fleet's gh wrapper ([`fleet::gh_wrap`]). Every argument, `--version` too, is the real
//! gh's, so it takes no front `main`.

fn main() {
    std::process::exit(fleet::gh_wrap::main())
}
