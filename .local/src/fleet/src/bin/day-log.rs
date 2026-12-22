//! day-log's front: `store` holds the gather its bash entry calls (day_log), and every other call is
//! the bash entry's, exec'd with the same arguments.
fn main() {
    fleet::front::main("day-log", fleet::day_log::store)
}
