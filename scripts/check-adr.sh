#!/usr/bin/env bash
# A branch passes when it adds or amends a decision record directly under
# docs/adr/, or when every commit that is not a merge carries the trailer
# "ADR: none — <reason>" with a reason (ADR 0001).
set -euo pipefail
base=${1:-origin/main}
git rev-parse --verify "$base^{commit}" >/dev/null
# R counts too: renumbering a record is a change to it, and git reports that
# as a rename, which an AM-only filter cannot see. Records in docs/adr/archive/
# do not count: they are history.
records=$(git diff --name-only --diff-filter=AMR "$base"...HEAD -- 'docs/adr/[0-9][0-9][0-9][0-9]-*.md')
if [ -n "$records" ]; then
  printf 'check-adr: decision records present\n%s\n' "$records"
  exit 0
fi
commits=$(git rev-list --no-merges "$base"..HEAD)
if [ -z "$commits" ]; then
  echo "check-adr: no commits ahead of $base" >&2
  exit 1
fi
# "none", then an em dash, an en dash or hyphens, then the reason.
exempt='^[[:space:]]*[Nn][Oo][Nn][Ee][[:space:]]*(—|–|-+)[[:space:]]*[^[:space:]]'
missing=0
for commit in $commits; do
  ok=0
  while IFS= read -r value; do
    if [[ $value =~ $exempt ]]; then ok=1; fi
  done < <(git log -1 --format='%(trailers:key=ADR,valueonly,unfold)' "$commit")
  if [ "$ok" -eq 0 ]; then
    if [ "$missing" -eq 0 ]; then
      echo "check-adr: add or amend a record in docs/adr/, or give each commit an 'ADR: none — <reason>' trailer (ADR 0001). Missing in:" >&2
    fi
    git log -1 --format='  %h %s' "$commit" >&2
    missing=1
  fi
done
if [ "$missing" -ne 0 ]; then
  exit 1
fi
echo "check-adr: every commit carries an 'ADR: none' trailer"
