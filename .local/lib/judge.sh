# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# judge.sh - what every judge lane shares: the rule ids its policy defines, the id that links a
# verdict to its call line, and its verdicts read back in one shape for Langfuse. The logic is
# `agent-core judge` (.local/src/fleet/src/judge.rs); the lists below are its data, read there too.
#
# A policy defines its rules as bullets that open with the id in parentheses, `- (gate) ...`;
# the policy file (the agent conf's PROMPT) is the one list, so a rule added there is valid
# here with no code change. A dispatch verdict names one, and naming none of them is an `error`;
# an ask verdict's rule is derived from its score (agent-ask, judge.rs `derive`). A verdict stays in its subject's store (an ask file's judge_* fields, fleet-dispatch's
# verdicts.jsonl) and carries judge_call, the id of its line in calls.jsonl; the caller passes it
# to agentctl-run as AGENTCTL_CALL_ID.

# shellcheck source=../src/agent-run/lib/calls.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../src/agent-run/lib/calls.sh"
# shellcheck source=fmt.sh
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/fmt.sh"   # JQ_EPOCH, for judge-eval

# The policy's criteria by what they do to an ask: a human one that holds sends it to the human,
# and so does a needed one that fails. Named here so the derive and the hard stops read one list.
# The first one met is the ask's `judge_rule`; takes-away leads, since the daily batch reads that
# rule to leave such an ask to the pager.
JUDGE_HUMAN_CRITERIA='takes-away knowledge external taste unclear-ask against-precedent fleet-scope'
JUDGE_NEEDED_CRITERIA='reversible'
# JUDGE_HARD_STOPS: what a DELAY_RULES row can never name, so no wait ever answers it: every rule
# the policy defines (tests/integ/agent_ask/agent_ask_judge.bats holds this list to it), `other`, which no type
# covers, and the types that are the human's by nature. A constant, because a failed read of the
# policy must not open the door.
# shellcheck disable=SC2034 # read by agent-ask
JUDGE_HARD_STOPS="$JUDGE_HUMAN_CRITERIA $JUDGE_NEEDED_CRITERIA gate grounded other product_taste human_fact human_physical_action credential_or_account"

# The impact levels, narrowest first: the judge picks one per decision. A human-stop rule is not
# a level: the derive flags it apart as `human_only` (docs/priority.md, "Ask impact").
# shellcheck disable=SC2034 # read by judge-eval
JUDGE_LEVELS='self repo fleet'

# _judge_core VERB ARGS... - one `agent-core judge` call, the conf dir passed by name. A checkout
# with no release build has a dangling .local/bin/agent-core: say so and return 127.
_judge_core() {
  command -v agent-core >/dev/null || {
    echo "judge: agent-core is not on PATH; build it: cargo build --release --features front --manifest-path ~/.dotfiles/.local/src/fleet/Cargo.toml" >&2
    return 127
  }
  AGENTCTL_CONF_DIR="${AGENTCTL_CONF_DIR-}" agent-core judge "$@"
}

# judge_rules <policy>: its rule ids, one per line.
judge_rules() { _judge_core rules "$1"; }

# judge_conf <key> <default>: AGENT_ASK_<key> when set (empty too), else ask-judge.conf's <key>,
# else the default. The set check stays here: the caller's AGENT_ASK_* need not be exported.
judge_conf() {
  local env="AGENT_ASK_$1"
  if [ -n "${!env+x}" ]; then printf '%s' "${!env}"; return 0; fi
  _judge_core conf "$1" "$2"
}

# judge_work_level <policy> <asks root> <item json>: a queue item's work, its PR's changed paths on
# stdin, rated on the ask levels, out one line "<level><TAB><evidence>": critical (a Judge
# authority name, or an ask the judge flagged human-only), fleet (a Fleet floor name) or repo.
# rc 2 when the policy cannot be read: a failed read must not open the door (JUDGE_HARD_STOPS).
# agent-land holds a critical landing for a second agent's verdict (validate_gate).
judge_work_level() { _judge_core work-level "$1" "$2" "$3"; }

# judge_call_id: a fresh call id, in the form agentctl-run gives its own.
judge_call_id() { _calls_core id; }

# judge_ask_docs <asks root>: every ask file under <root>/<project>/ as one JSON object a line of
# its `key: value` fields, the first line of a key winning (agent-ask's `field`).
judge_ask_docs() { _judge_core ask-docs "$1"; }

# judge_verdicts <asks root> <verdicts.jsonl>: every verdict that names its call, one JSON line
# each: {agent, subject, project, value, rule, reason, level, judge_call, at}. An approval the ask
# judge never sent to the model has no call and is left out; so is every verdict written before
# judge_call existed.
judge_verdicts() { _judge_core verdicts "$1" "$2"; }

# judge_langfuse_events <calls.jsonl> <since epoch> <mark epoch>: judge_verdicts lines on stdin,
# out one Langfuse score-create event per verdict judged after <mark> and since <since> whose call
# has a session id. Each event carries `epoch` at the top level for the caller's mark; strip it
# before sending.
judge_langfuse_events() { _judge_core langfuse-events "$1" "$2" "$3"; }
