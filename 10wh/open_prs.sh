#!/bin/bash
# Opens the PRs listed in prs.tsv, in rank order. Skips branches that already have one, so it is safe to run again.
# open_prs.sh          check everything, open nothing
# open_prs.sh --open   open the PRs; stops at the first error
set -uo pipefail
cd "$(dirname "$0")" || exit 1
repo=laurens-pilot/ente; mode=${1:-check}; bad=0
while IFS=$'\t' read -r slug title <&3; do
  head=laurens/10wh-$slug; body=$slug.md
  if [ "$(head -1 "$body")" != "10WH (10x Win Hunt)" ]; then echo "BAD  $slug: label missing at the top"; bad=1; continue; fi
  files=$(gh api "repos/$repo/compare/main...$head" --jq '"\(.ahead_by) commit(s), \(.files | length) files"' 2>&1) || { echo "BAD  $slug: $files"; bad=1; continue; }
  url=$(gh api "repos/$repo/pulls?state=all&head=${repo%%/*}:$head" --jq '.[0].html_url // ""') || { echo "BAD  $slug: cannot list PRs"; bad=1; continue; }
  if [ -n "$url" ]; then echo "HAS  $slug: $url"; continue; fi
  if [ "$mode" != --open ]; then echo "OK   $slug: $files | $title"; continue; fi
  url=$(gh api "repos/$repo/pulls" -f title="$title" -f head="$head" -f base=main -F body=@"$body" --jq .html_url 2>&1) || { echo "FAIL $slug: $url"; exit 1; }
  echo "NEW  $slug: $url"
done 3< prs.tsv
exit $bad
