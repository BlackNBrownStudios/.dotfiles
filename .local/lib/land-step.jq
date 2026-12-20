# land-step.jq -- the one jq definition of a queue item that lands a PR it cannot record: a land step, the follow-up a
# blocked session files to land its item's PR later (one-shot references/landing.md "Blocked on another queue item").
# Its headline (title, else the first non-blank task line, as fleet-dispatch item_headline reads it; `agent-queue add
# "<task>"` stores no title) starts with the word land and names each PR it lands as <owner>/<repo>#<n> or its forge
# pull URL, or its pr: does: the rule the queue admits it by (fleet src/queue/admit.rs land_step, which also wants each
# PR OPEN; the readers ask only about an open PR). A bare #<n> names no repo, so a headline with one is no step. It
# rarely carries the PR in pr: (agent-queue set's pr_claim, fleet src/queue/setlink.rs, takes only a PR whose body names the item). Readers: fleet-dispatch pr_twin_owner (reap starts no second lander while the step is queued, running, or in review with its session live); fleet-bench prs and fleet-sessions pr_owner (the
# close verdict reads the PR handed to it) read its Rust twin (admit.rs land_step_refs), so a land step owns its PR there too. Why: agent-33 sat keep on #5733 behind hold:forgejo
# while land-ar-9360-once-git-kblab-me-answers owned its landing (ar-9523). A def only: callers prepend the file's text.
def land_step_refs:
  ((.title // "" | tostring | select(test("\\S")))
    // ([(.task // "" | tostring) | split("\n")[] | select(test("\\S")) | sub("^\\s+"; "")][0] // "")) as $t
  | ($t | ascii_downcase | [scan("https?://[^/ ]+/[a-z0-9_.-]+/[a-z0-9_.-]+/pulls?/[0-9]+|[a-z0-9_.-]+/[a-z0-9_.-]+#[0-9]+")]) as $refs
  | ([(.pr // "" | tostring | ascii_downcase | split(" ")[] | select(test("^[^/ ]+/[^/ ]+#[0-9]+$")))] + $refs) as $all
  | if ($t | test("^[Ll]and([^A-Za-z]|$)")) and ($all | length) > 0
      and (reduce $refs[] as $r ($t | ascii_downcase; split($r) | join(" ")) | test("#[0-9]") | not)
    then $all | map(sub("^https?://[^/]+/(?<o>[^/]+)/(?<r>[^/]+)/pulls?/(?<n>[0-9]+)$"; "\(.o)/\(.r)#\(.n)"))
    else [] end;
# lands_pr(<owner/repo#n, lowercased>): this item is a land step of that PR.
def lands_pr($ref): land_step_refs | any(. == $ref);
