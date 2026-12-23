#!/usr/bin/env bash
# Land the current branch on main only after GitHub CI passed on it.
#
#   scripts/land.sh            push the branch, open (or reuse) its pull request, wait for
#                              every check but the macOS one, then fast-forward main to it
#
# main never moves to a commit CI has not seen green, macOS aside: its runners are often queued,
# so that check runs on and a failure is fixed in a follow-up. The branch must be ahead of
# origin/main (rebase first if main moved); nothing is merged or squashed.
set -euo pipefail
cd "$(dirname "$0")/.."

branch=$(git rev-parse --abbrev-ref HEAD)
if [ "$branch" = main ] || [ "$branch" = HEAD ]; then
    echo 'Run this on a branch, not main.' >&2
    exit 2
fi
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    echo 'Commit or stash your changes first.' >&2
    exit 2
fi
git fetch -q origin main
if ! git merge-base --is-ancestor origin/main HEAD; then
    echo 'origin/main moved: rebase this branch on it first (git rebase origin/main).' >&2
    exit 1
fi

repo=$(git remote get-url origin | sed -E 's#(git@github.com:|https://github.com/)##; s#\.git$##')
sha=$(git rev-parse HEAD)
git push -q -u origin "HEAD:$branch"
# REST only: pull requests trigger CI (.github/workflows/ci.yml).
if [ -z "$(gh api "repos/$repo/pulls?head=${repo%%/*}:$branch&state=open" --jq '.[0].number // empty')" ]; then
    gh api "repos/$repo/pulls" -f title="$(git log -1 --format=%s)" -f head="$branch" -f base=main \
        -f body="$(git log -1 --format=%b)" --jq '.html_url'
fi
echo "==> Waiting for CI on $branch (${sha:0:7})"
while :; do
    sleep 30
    runs=$(gh api "repos/$repo/commits/$sha/check-runs?per_page=100" \
        --jq '[.check_runs[] | select(.app.slug == "github-actions" and .name != "build and check (macos-latest)")]')
    total=$(jq length <<<"$runs")
    pending=$(jq '[.[] | select(.status != "completed")] | length' <<<"$runs")
    failed=$(jq -r '.[] | select(.status == "completed" and (.conclusion | IN("success", "skipped", "neutral") | not)) | .name' <<<"$runs")
    if [ -n "$failed" ]; then
        printf 'CI failed:\n%s\n' "$failed" >&2
        exit 1
    fi
    if [ "$total" -gt 0 ] && [ "$pending" -eq 0 ]; then
        break
    fi
    echo "    $pending of $total checks still running"
done

git fetch -q origin main
if ! git merge-base --is-ancestor origin/main HEAD; then
    echo 'origin/main moved while CI ran: rebase and land again.' >&2
    exit 1
fi
git push origin "HEAD:main"
echo "Landed $branch on main."
# target/ only grows: drop what cargo will not reuse. Never fails a landing.
scripts/prune-target.sh || true
