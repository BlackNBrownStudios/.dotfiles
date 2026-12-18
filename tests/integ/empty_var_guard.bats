#!/usr/bin/env bats
# empty-var-guard.py: a cp, rsync or rm path may not reach / through an unset or empty variable
# (ar-10211: `cp -r "$Q"/. "$T"/` with Q empty copied the root filesystem into /tmp).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GUARD="$BATS_TEST_DIRNAME/../../.claude/hooks/empty-var-guard.py"
  export EMPTY= SET=/srv/data
  unset UNSET
}

at() { jq -nc --arg c "$1" '{tool_name:"Bash", cwd:"/tmp", tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'empty-var-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "the 2026-12-17 command is denied, naming the variable and the fix" {
  run at 'Q=$(store_dir queue 2>/dev/null || echo); cp -r "$Q"/. "$T"/'
  denied
  assert_output --partial 'when Q is empty or unset'
  assert_output --partial '${Q:?}'
}

@test "cp, rsync and rm on \"\$EMPTY\"/ and \"\${UNSET}\"/ are each denied" {
  local c
  for c in 'cp -r "$EMPTY"/ /tmp/x' 'cp -r "${UNSET}"/ /tmp/x' 'cp -a "$EMPTY"/. /tmp/x' \
    'rsync -a "$EMPTY"/ /tmp/x' 'rsync -avz --exclude .git "${UNSET}"/ /tmp/x' \
    'rm -rf "$EMPTY"/' 'rm -rf "${UNSET}"/' 'rm -rf "$UNSET"/*' 'rm -rf "$EMPTY/usr"' \
    'cp -t /tmp/x -r "$UNSET"/' 'cp -r --target-directory=/tmp/x "$UNSET"/.' \
    'X=; rm -rf "$X"/' 'export X=; cp -r "$X"/ /tmp/x' 'rm -rf "$(pwd_of x)"/' 'rm -rf "${UNSET:+/a}"/' \
    'sudo rm -rf "$UNSET"/' 'bash -c '"'"'rm -rf "$UNSET"/'"'"'' 'eval rm -rf "$UNSET"/' \
    'X=/tmp/x; (X=; rm -rf "$X"/)' 'rm -rf /tmp/$UNSET' 'cp -r $(store_dir queue)/. "$T"/' \
    'cp -r `store_dir queue`/. /tmp/x' 'rm -rf $(dirname $(f))/' 'echo $(rm -rf "$UNSET"/)' \
    'while read -r d; do cp -r "$d"/. /tmp/x; done'; do
    echo "case: $c"; run at "$c"
    denied
  done
}

@test "a set variable, a guarded expansion and a non-root result pass" {
  local c
  for c in 'cp -r "$SET"/ /tmp/x' 'rm -rf "$SET"/*' 'X=/tmp/x; rm -rf "$X"/' 'export X=/tmp/x; cp -r "$X"/. /tmp/y' \
    'rm -rf "${UNSET:?}"/' 'cp -r "${UNSET:-/tmp/x}"/ /tmp/y' 'rm -rf "$UNSET"' 'rm -rf "$UNSET"/tmp/a/b' \
    'cp -r src/ "$UNSET"/' 'rsync -a src/ "$UNSET"/' 'cp -r /tmp/a /tmp/b' 'echo "$UNSET"/' \
    'X=/tmp/x bash -c '"'"'rm -rf "$X"/'"'"'' '(X=; true); X=/tmp/x; rm -rf "$X"/' 'rm -rf /tmp/a/$UNSET' \
    'for d in /tmp/a /tmp/b; do rm -rf "$d"/*; done' 'rm -rf /tmp/$$' 'rm -rf /tmp/$RANDOM' 'rm -rf "/tmp/${$}"' \
    'rm -rf /tmp/$((n + 1))' 'cp -r "$(mktemp -d)"/a /tmp/x' 'D=$(mktemp -d); rm -rf "${D:?}"/'; do
    echo "case: $c"; run at "$c"
    allowed
  done
}

@test "runs in walker-guards: the one deny names it" {
  run bash -c 'jq -nc --arg c "$1" '"'"'{tool_name:"Bash", cwd:"/tmp", tool_input:{command:$c}}'"'"' | python3 "$2"' _ \
    'cp -r "$UNSET"/. /tmp/x' "$BATS_TEST_DIRNAME/../../.claude/hooks/walker-guards.py"
  denied
}
