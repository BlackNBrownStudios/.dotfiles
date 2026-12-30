//! coord-watch: follow a plan's follow-through ids on the notes ingest feed and the store sync feed. Its verbs: [`fleet::coord_watch`].

fn main() {
    fleet::front::main_native("coord-watch", fleet::coord_watch::main)
}
