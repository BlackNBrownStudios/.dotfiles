# shellcheck shell=bash
# capabilities.md's human-only table for bash: fleet-dispatch reads it (the person a human-rule skip names, judge_ask,
# and the policy sig). The table is read once, in agent_core::capabilities, through `agent-core capabilities`; agent-ask
# (`capability-keys` and the post check) calls the same module in process. A key means the act its row names and not
# whatever its name suggests (a SOPS secret is not `store-credential`; ar-7495).

# capability_acts <doc>: each row of the human-only table in <doc> (its `## The human's` section) as `<key>: <action>`,
# one per line; nothing when <doc> cannot be read. The dispatch judge reads these lines.
capability_acts() { agent-core capabilities acts "$1"; }

# capability_keys <doc>: the keys of that table, one per line.
capability_keys() { agent-core capabilities keys "$1"; }
