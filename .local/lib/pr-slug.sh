# shellcheck shell=bash
# pr-slug.sh: pr_item_slug <owner/repo> <N> prints the agent-queue slug of a PR's owner item, the one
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
