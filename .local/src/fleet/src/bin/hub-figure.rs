//! hub-figure: print one hub figure from a cache kept fresh in the background, for the tmux status
//! bar and the status scripts. There is no bash tool behind it, so `--version` says `bash none`.
//! Its code: [`fleet::figure`].

fn main() {
    fleet::front::main_native("hub-figure", fleet::figure::run)
}
