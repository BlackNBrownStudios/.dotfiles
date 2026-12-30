# shellcheck shell=bash
# ann <job id> <message>...: $ANN_DIR/ann.<job id>, the failure annotations gh api answers for that check run, the runner's
# own "Process completed" line last, as GitHub adds it to every failed step.
ann() {
  local id=$1; shift
  printf '%s\n' "$@" "Process completed with exit code 1." \
    | jq -Rsc 'split("\n")[:-1] | map({annotation_level: "failure", message: .})' > "$ANN_DIR/ann.$id"
}
