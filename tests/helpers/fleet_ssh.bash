# shellcheck shell=bash
# A fleet whose workers answer on this machine, for a test of a tool that reaches a worker.

# fleet_ssh_here <worker>...: these workers as the roster, and an `ssh` that runs each call here and logs it as
# "<worker> <command>" in $HOME/ssh.calls. A call matching STUB_SSH_FAIL exits 255, as ssh does when it is lost.
fleet_ssh_here() {
  FLEET_HOSTS_JSON=$(printf '%s\n' "$@" | jq -cR '{name: ., dest: ., port: 22}')
  export FLEET_HOSTS_JSON FLEET_HOST=here
  cat > "$SANDBOX/bin/ssh" <<'EOF'
#!/usr/bin/env bash
# The last words are the worker, the remote env and the quoted command (src/host_ssh.rs ssh_argv).
worker=${*: -3:1}
eval "set -- ${*: -1}"
while [[ $1 == *=* ]]; do export "$1"; shift; done
echo "$worker $*" >> "$HOME/ssh.calls"
[ -z "${STUB_SSH_FAIL:-}" ] || ! [[ "$*" =~ $STUB_SSH_FAIL ]] || exit 255
"$@"
EOF
  chmod +x "$SANDBOX/bin/ssh"
}
