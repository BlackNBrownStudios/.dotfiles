# shellcheck shell=bash
# lib/harness.sh - what the harnesses that take the prompt as a string share (agy, codex): reading it
# out of the caller's claude-dialect args and opening it with the headless rule. claude.sh keeps its
# own rule, with a plan-mode clause, as a system prompt.

HARNESS_HEADLESS_RULE="You are running headless with no human present. Never ask for approval or wait on anyone: execute the task directly and report what you did."

# harness_prompt <claude-dialect args...> -> sets HARNESS_INPUT (the prompt under the headless rule)
# and HARNESS_REST (every other arg, in order). The prompt is -p/--print's value, else the first
# bare word, else stdin when it is not a terminal.
# shellcheck disable=SC2034 # HARNESS_INPUT and HARNESS_REST are read by the harness that calls it
harness_prompt() {
  local a input="" rest=() i args=("$@")
  for ((i = 0; i < ${#args[@]}; i++)); do
    a="${args[i]}"
    case "$a" in
      -p|--print)
        if [ $((i + 1)) -lt ${#args[@]} ] && [ "${args[i + 1]:0:1}" != - ]; then input="${args[i + 1]}"; i=$((i + 1)); fi ;;
      *) if [ -z "$input" ] && [ "${a:0:1}" != - ]; then input="$a"; else rest+=("$a"); fi ;;
    esac
  done
  [ -n "$input" ] || [ -t 0 ] || input="$(cat)"
  HARNESS_REST=("${rest[@]+"${rest[@]}"}")
  HARNESS_INPUT="$HARNESS_HEADLESS_RULE

$input"
}
# Rust or bash: Bash: the launcher builds one environment and execs the harness; role, route and budget turn conf files into that environment and read no store, and harness is glue | carried by: stays | system: dispatch
