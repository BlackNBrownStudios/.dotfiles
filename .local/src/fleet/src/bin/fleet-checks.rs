//! fleet-checks: the telemetry checks (boot-cause, provider-status, token-expiry and the rest in
//! [`fleet::checks::CHECKS`]), one binary run under each check's name. There is no bash behind any of
//! them, so `--version` says `bash none`.

fn main() {
    fleet::checks::main()
}
