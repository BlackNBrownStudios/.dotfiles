# shellcheck shell=bash
# pr-slug.sh: the agent-queue slugs built from a longer name, each kept inside slugify's 40-character cut so
# the name a filer records is the item agent-queue files. A PR's owner item (pr_item_slug) is fleet src/land/adopt.rs's.
# validate_item_slug <item> [<head>] prints validate-<item>-<head:0:8>, the second agent's review of <item>'s PR at
# <head>, which fleet-dispatch validate files and agent-land records as the item's validate: and tells its session by;
# given no head, the prefix every head's name shares, ending in "-". Its one home is fleet src/land/validate.rs
# (validate_slug), read through agent-land's store, beside this file's ../bin.
validate_item_slug() { "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../bin/agent-land" store validate-slug -- "$1" "${2-}"; }

# deploy_item_slug <pr> <step> <owner/repo> prints after-deploy-<pr>-<sha1 of step:7>-<repo>, the item one After
# deploy: step is filed as, in agent-queue's own form (src/queue/takes.rs slugify): lowercase, each run outside
# [a-z0-9] one "-", cut at 40. The repo goes last, so the cut takes it first; the hash is of the step alone, so
# moving its at: adds none twice. Why: the raw `.dotfiles` put "...-.dotfiles" in --run while the item was filed
# "...-dotfiles", so deploy-step found no item (ar-10195 review).
deploy_item_slug() {
  local slug
  slug=$(tr 'A-Z' 'a-z' <<<"after-deploy-$1-$(printf '%s' "$2" | sha1sum | cut -c1-7)-${3##*/}" | sed -E 's/[^a-z0-9]+/-/g; s/^-//; s/-$//')
  slug=${slug:0:40}
  printf '%s\n' "${slug%-}"
}
