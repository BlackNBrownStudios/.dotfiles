#!/usr/bin/env bats
# release-state: how a gitops file's pin is read, beside release_state.bats and its _part2 and _part3, on their
# sandbox (release_state/common.bash): a bare remote for the pins, a kubectl stub that prints $KUBE_IMAGE.

bats_require_minimum_version 1.5.0

load 'release_state/common'

@test "a kustomize digest pin reads as the short digest the live probe reports, over a tag beside it" {
  local dg=sha256:6d2f5998ffb86869bd594f37b8f20bf7036ccfb5f9750e3ea5a49b3ce48d3cd2
  printf 'images:\n  - name: reg/web\n    newTag: pre-abc\n    digest: "%s"  # sha-abc\n  - name: reg/other\n    digest: sha256:0000000000000000\nresources: []\n' "$dg" \
    > "$CLONE/apps/web/kustomization.yaml"
  git -C "$CLONE" commit -qam digest; git -C "$CLONE" push -q origin main 2>/dev/null
  export KUBE_IMAGE="reg/web@$dg"
  "$RS" refresh >/dev/null
  [ "$(field web-preview .pinned.value)" = sha256:6d2f5998ffb8 ]
  [ "$(field web-preview .live.value)" = sha256:6d2f5998ffb8 ]
  [ "$(field web-preview .status)" = ok ]
  [ "$(field web-preview .pinned.prev)" = pre-abc ]
}
