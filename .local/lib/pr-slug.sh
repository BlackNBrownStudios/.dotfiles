# shellcheck shell=bash
# pr-slug.sh: the agent-queue slugs built from a longer name, each kept inside slugify's 40-character cut so
# the name a filer records is the item agent-queue files.
# pr_item_slug <owner/repo> <N> prints the slug of a PR's owner item, the one
# fleet-dispatch adopt-prs files a stranded PR under and finds it by on the next probe.
# Owner and repo are in the slug, so two repos' PR #N never share one. agent-queue cuts a slug at 40
# (slugify), which gave every PR of a long repo the same slug (ar-6756): past 40, the repo part is cut
# and a hash of the whole repo name keeps the repos apart, and the PR number stays whole at the end.
pr_item_slug() {
  local slug
  slug=$(tr 'A-Z' 'a-z' <<<"pr-${1%%/*}-${1#*/}-$2" | sed -E 's/[^a-z0-9-]+/-/g; s/-+/-/g')
  if [ ${#slug} -gt 40 ]; then
    slug=${slug:0:$((40 - ${#2} - 8))}
    slug="${slug%-}-$(sha1sum <<<"$1" | cut -c1-6)-$2"
  fi
  printf '%s\n' "$slug"
}

# validate_item_slug <item> [<head>] prints validate-<item>-<head:0:8>, the second agent's review of <item>'s PR at
# <head>: fleet-dispatch validate files it, agent-land records it as the item's validate: and tells its session by
# it. Given no head, it prints the prefix every head's name shares, ending in "-". Past 40, the item part is cut and
# a hash of the whole item keeps two items apart; the head stays whole at the end, where agent-land reads it back
# (vslug##*-). Why: an uncapped name pointed validate: at no item, so a long item's verdict could not post (ar-6952).
validate_item_slug() {
  local pre="validate-$1" head=${2:-}
  [ $((${#pre} + 9)) -le 40 ] || { pre=${pre:0:24}; pre="${pre%-}-$(sha1sum <<<"$1" | cut -c1-6)"; }
  printf '%s-%s\n' "$pre" "${head:0:8}"
}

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
