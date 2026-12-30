//! agent-sms: print the newest SMS verification code sent to an allowlisted agent phone. There is
//! no bash tool behind it, so `--version` says `bash none`. Its code: [`fleet::sms`].

fn main() {
    fleet::front::main_native("agent-sms", fleet::sms::run)
}
