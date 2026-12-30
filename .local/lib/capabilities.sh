# shellcheck shell=bash
# capabilities.md's human-only table for bash: fleet-dispatch reads it (the person a human-rule skip names, judging.rs). The table is read once, in agent_core::capabilities, through `agent-core capabilities`; agent-ask
# (`capability-keys` and the post check) calls the same module in process. A key means the act its row names and not
# whatever its name suggests (a SOPS secret is not `store-credential`; ar-7495).

# capability_keys <doc>: the keys of that table, one per line.
capability_keys() { agent-core capabilities keys "$1"; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions
