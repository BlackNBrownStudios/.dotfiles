# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# judge.sh - the judge's criteria and level lists, which agent-core reads as data
# (agent-core shlib.rs). The logic is `agent-core judge` (.local/src/fleet/src/judge.rs; `agent-core judge rules
# <policy>` lists a policy's rule ids); the lists below are its data, read there too.
#
# A policy defines its rules as bullets that open with the id in parentheses, `- (gate) ...`;
# the policy file (the agent conf's PROMPT) is the one list, so a rule added there is valid
# here with no code change. A dispatch verdict names one, and naming none of them is an `error`;
# an ask verdict's rule is derived from its score (agent-ask, judge.rs `derive`). A verdict stays in its subject's store (an ask file's judge_* fields, fleet-dispatch's
# verdicts.jsonl) and carries judge_call, the id of its line in calls.jsonl; the caller passes it
# to agentctl-run as AGENTCTL_CALL_ID.

# The policy's criteria by what they do to an ask: a human one that holds sends it to the human,
# and so does a needed one that fails. Named here so the derive and the hard stops read one list.
# The first one met is the ask's `judge_rule`; takes-away leads, since `agent-ask batch --take`
# reads that rule to leave such an ask to be answered by name.
JUDGE_HUMAN_CRITERIA='takes-away knowledge external taste unclear-ask against-precedent fleet-scope ci-capacity'
JUDGE_NEEDED_CRITERIA='reversible'
# JUDGE_HARD_STOPS: what a DELAY_RULES row can never name, so no wait ever answers it: every rule
# the policy defines (tests/integ/agent_ask/agent_ask_judge.bats holds this list to it), `other`, which no type
# covers, and the types that are the human's by nature or by their order (ci_capacity_ops). A
# constant, because a failed read of the policy must not open the door.
# shellcheck disable=SC2034 # read by agent-ask
JUDGE_HARD_STOPS="$JUDGE_HUMAN_CRITERIA $JUDGE_NEEDED_CRITERIA gate grounded other product_taste human_fact human_physical_action credential_or_account ci_capacity_ops"

# The impact levels, narrowest first: the judge picks one per decision. A human-stop rule is not
# a level: the derive flags it apart as `human_only` (docs/priority.md, "Ask impact").
# shellcheck disable=SC2034 # read by agent-core and agent-ask
JUDGE_LEVELS='self repo fleet'

# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions
