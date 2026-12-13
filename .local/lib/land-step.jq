# land-step.jq -- the one jq definition of a queue item that lands a PR it cannot record: a land step, the follow-up a
# blocked session files to land its item's PR later (one-shot references/landing.md "Blocked on another queue item").
# Its title starts with the word land and names each PR it lands as <owner>/<repo>#<n> or its forge pull URL, the rule
# the queue admits it by (fleet src/queue/admit.rs land_step); a bare #<n> names no repo, so a title with one is no step.
# It cannot carry the PR in pr: (agent-queue check_pr_claim takes only a PR whose body names the item, and that body
# names the item it lands into). Readers: fleet-sessions pr_owner (the close verdict reads the PR handed to it) and
# fleet-dispatch pr_twin_owner (reap starts no second lander). Why: agent-33 sat keep on #5733 behind hold:forgejo
# while land-ar-9360-once-git-kblab-me-answers owned its landing (ar-9523). A def only: callers prepend the file's text.
def land_step_refs:
  ((.title // "") | tostring) as $t
  | ($t | ascii_downcase | [scan("https?://[^/ ]+/[a-z0-9_.-]+/[a-z0-9_.-]+/pulls?/[0-9]+|[a-z0-9_.-]+/[a-z0-9_.-]+#[0-9]+")]) as $refs
  | if ($t | test("^[Ll]and([^A-Za-z]|$)")) and ($refs | length) > 0
      and (reduce $refs[] as $r ($t | ascii_downcase; split($r) | join(" ")) | test("#[0-9]") | not)
    then $refs | map(sub("^https?://[^/]+/(?<o>[^/]+)/(?<r>[^/]+)/pulls?/(?<n>[0-9]+)$"; "\(.o)/\(.r)#\(.n)"))
    else [] end;
# lands_pr(<owner/repo#n, lowercased>): this item is a land step of that PR.
def lands_pr($ref): land_step_refs | any(. == $ref);
