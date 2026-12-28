#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# The daily job (spec F18, D-F18-18): yesterday's shared rows into one pull request on
# ever-co/fire-kb. Run at 03:00 UTC by the scheduled job of the ingest's image, with a token that
# may push branches and open pull requests on ever-co/fire-kb only (GH_TOKEN).
#
#   STATS_ENV   dev | stage | prod — in the branch name, so the three ingests never share one
#   DATA        the ingest's volume (default /data/rows)
#   KB_ROOT     the state root the ingest's release is synced into (default /data/kb)
#   CHECKOUT    a working copy of ever-co/fire-kb (default /data/fire-kb)
#
# Steps 1–4 and 6 are `stats-ingest publish`; this script does what needs git and the code host:
# the knowledge base's generator and validator, the commit, the push, the pull request, and the
# rebuild of an earlier day whose pull request no longer merges (step 7).
set -eu

STATS_ENV="${STATS_ENV:?dev, stage or prod}"
DATA="${DATA:-/data/rows}"
KB_ROOT="${KB_ROOT:-/data/kb}"
CHECKOUT="${CHECKOUT:-/data/fire-kb}"
DAY="${DAY:-$(date -u -d yesterday +%F)}"
BRANCH="stats/${STATS_ENV}/${DAY}"

publish_day() {
  day="$1"
  branch="stats/${STATS_ENV}/${day}"
  git -C "$CHECKOUT" fetch --quiet origin develop
  git -C "$CHECKOUT" checkout --quiet -B "$branch" origin/develop
  files="$(stats-ingest publish --data "$DATA" --kb "$CHECKOUT" --day "$day" --kb-root "$KB_ROOT")"
  if [ -z "$files" ]; then
    echo "stats-publish: no row for $day"
    return 0
  fi
  # Step 4: the knowledge base's generator and validator (KR-81).
  (cd "$CHECKOUT" && kb results && kb validate)
  rows="$(grep -c '' $(echo "$files" | sed "s|^|$CHECKOUT/|") | awk -F: '{ s += $NF } END { print s }')"
  git -C "$CHECKOUT" add results
  git -C "$CHECKOUT" commit --quiet -m "stats: rows of ${day} (${rows} rows)"
  git -C "$CHECKOUT" push --quiet --force-with-lease origin "$branch"
  url="$(gh pr view "$branch" --repo ever-co/fire-kb --json url --jq .url 2>/dev/null || true)"
  if [ -z "$url" ]; then
    url="$(gh pr create --repo ever-co/fire-kb --base develop --head "$branch" \
      --title "stats: rows of ${day}" --label stats-rows \
      --body-file "$DATA/published/${day}.md")"
  fi
  stats-ingest mark --data "$DATA" --day "$day" --pull-request "$url"
}

publish_day "$DAY"

# Step 7: an earlier day whose pull request no longer merges is rebuilt on the current develop
# from that day's incoming file, and pushed again to its own branch.
for open in $(gh pr list --repo ever-co/fire-kb --label stats-rows --state open \
  --json headRefName,mergeable --jq ".[] | select(.mergeable == \"CONFLICTING\") | .headRefName" \
  | grep "^stats/${STATS_ENV}/" || true); do
  publish_day "${open##*/}"
done

# Retention (D-F18-19): a day closed 30 days ago, and rejected rows after 30 days.
for closed in $(gh pr list --repo ever-co/fire-kb --label stats-rows --state closed \
  --json headRefName,closedAt --jq '.[] | "\(.headRefName) \(.closedAt[0:10])"' \
  | grep "^stats/${STATS_ENV}/" | tr ' ' '|' || true); do
  branch="${closed%%|*}"
  stats-ingest mark --data "$DATA" --day "${branch##*/}" --closed-on "${closed##*|}"
done
stats-ingest prune --data "$DATA" --today "$(date -u +%F)"
echo "stats-publish: ${BRANCH} done"
