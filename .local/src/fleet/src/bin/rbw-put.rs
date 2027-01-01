//! rbw-put: create one rbw entry from stdin, with no tty needed (`fleet::rbw_put`).

fn main() {
    fleet::front::main_native("rbw-put", fleet::rbw_put::main)
}
