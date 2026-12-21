#!/usr/bin/env bash
# Stops a release unless the ci workflow passed on the commit being released.
#   scripts/require-ci-green.sh [--wait] <sha>     (needs GH_TOKEN and GITHUB_REPOSITORY, as in Actions)
# A release builds from one commit; this makes sure that commit is one CI has checked in full,
# so nothing ships that only a branch's narrowed run (or no run) looked at.
# With --wait, waits for any in-progress full ci run on <sha> before failing.
set -euo pipefail
wait_ci=false
if [ "${1:-}" = "--wait" ]; then
    wait_ci=true
    shift
fi
sha="${1:?usage: require-ci-green.sh [--wait] <sha>}"
# Only a full run counts: a push to main or a manual run. A pull request's run skips the
# areas the branch did not touch, and a push to another branch may check nothing at all (ci
# stops at once unless other pull requests are stacked on it).
while :; do
    runs=$(gh api "repos/$GITHUB_REPOSITORY/actions/workflows/ci.yml/runs?head_sha=$sha&per_page=100" \
        --jq '[.workflow_runs[] | select(.event == "workflow_dispatch" or (.event == "push" and .head_branch == "main"))]')
    passed=$(jq '[.[] | select(.status == "completed" and .conclusion == "success")] | length' <<<"$runs")
    if [ "${passed:-0}" -gt 0 ]; then
        echo "ci passed in full on $sha"
        exit 0
    fi
    pending=$(jq '[.[] | select(.status != "completed")] | length' <<<"$runs")
    if [ "$wait_ci" != "true" ] || [ "${pending:-0}" -eq 0 ]; then
        break
    fi
    echo "waiting for full ci on ${sha:0:12} ($pending run(s) still running)..."
    sleep 20
done
echo "::error title=ci has not passed in full on ${sha:0:12}::Land the commit through scripts/land.sh (or wait for its ci run to pass), then release again."
exit 1
