# shellcheck shell=bash
# pr-slug.sh: the agent-queue slugs built from a longer name, each kept inside slugify's 40-character cut so
# the name a filer records is the item agent-queue files. A PR's owner item (pr_item_slug) is fleet src/dispatch/adopt.rs's.
# validate_item_slug <item> [<head>] prints validate-<item>-<head:0:8>, the second agent's review of <item>'s PR at
# <head>: fleet-dispatch validate files it, agent-land records it as the item's validate: and tells its session by
# it. Given no head, it prints the prefix every head's name shares, ending in "-". Past 40, the item part is cut and
# a hash of the whole item keeps two items apart; the head stays whole at the end, where agent-land reads it back
# (vslug##*-). Why: an uncapped name pointed validate: at no item, so a long item's verdict could not post (ar-6952).
# The native verb names it by fleet src/dispatch/validate.rs validate_slug, a port kept until agent-land's gates are
# native: tests/unit/pr_slug.bats and that file's tests pin the same names.
validate_item_slug() {
  local pre="validate-$1" head=${2:-}
  [ $((${#pre} + 9)) -le 40 ] || { pre=${pre:0:24}; pre="${pre%-}-$(sha1sum <<<"$1" | cut -c1-6)"; }
  printf '%s-%s\n' "$pre" "${head:0:8}"
}

# queue_slug <name> prints it in agent-queue's own form (src/queue/takes.rs slugify): lowercase, each run outside
# [a-z0-9] one "-", none at either end. A name the filer passes on (--run, --after) goes through it first.
queue_slug() { tr 'A-Z' 'a-z' <<<"$1" | sed -E 's/[^a-z0-9]+/-/g; s/^-//; s/-$//'; }

# deploy_item_slug <pr> <step> <owner/repo> prints after-deploy-<pr>-<sha1 of step:7>-<repo>, the item one After
# deploy: step is filed as, a queue_slug cut at 40. The repo goes last, so the cut takes it first; the hash is of the step alone, so
# moving its at: adds none twice. Why: the raw `.dotfiles` put "...-.dotfiles" in --run while the item was filed
# "...-dotfiles", so deploy-step found no item (ar-10195 review).
deploy_item_slug() {
  local slug
  slug=$(queue_slug "after-deploy-$1-$(printf '%s' "$2" | sha1sum | cut -c1-7)-${3##*/}")
  slug=${slug:0:40}
  printf '%s\n' "${slug%-}"
}
