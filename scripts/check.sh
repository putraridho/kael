#!/usr/bin/env bash
set -eu

fast=0
if [ "$#" -gt 0 ]; then
    if [ "$#" -eq 1 ] && [ "$1" = "--fast" ]; then
        fast=1
    else
        echo "Usage: scripts/check.sh [--fast]" >&2
        exit 2
    fi
fi

# Outside CI one heavy build runs at a time on this machine: a second gate waits its turn.
if [ -z "${CI:-}" ] && [ "${JEV_CHECK_LOCK:-on}" != off ] && command -v flock >/dev/null 2>&1; then
    jev_lock_dir="${XDG_CACHE_HOME:-$HOME/.cache}"
    mkdir -p "$jev_lock_dir"
    exec 9>"$jev_lock_dir/kael-heavy.lock"
    flock -n 9 || { echo '==> Waiting for another heavy build on this machine to finish'; flock 9; }
fi

# A shared compiler cache when sccache is installed.
if [ -z "${RUSTC_WRAPPER:-}" ] && command -v sccache >/dev/null 2>&1; then
    export RUSTC_WRAPPER=sccache
fi

# CI runs every step, but a pull request's run (JEV_CHECK_SCOPE=ci) skips the areas the branch
# did not touch. A local run tests what this branch changed since origin/main
# (cargo xtask gate-scope); JEV_CHECK_ALL=1 runs every step locally too.
full=1 engine='' pty=1
if [ "${JEV_SCOPE_PRECOMPUTED:-}" = 1 ]; then
    full="${JEV_SCOPE_FULL:-1}"
    engine="${JEV_SCOPE_ENGINE:-}"
    pty="${JEV_SCOPE_PTY:-1}"
elif [ "${JEV_CHECK_ALL:-}" != 1 ] && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    if [ -z "${CI:-}" ]; then
        eval "$(cargo xtask gate-scope)"
    elif [ "${JEV_CHECK_SCOPE:-}" = ci ]; then
        eval "$(cargo xtask gate-scope --ci)"
    fi
fi
# JEV_CHECK_STEPS runs only the named steps, so CI can spread the gate over parallel jobs:
# engine-clippy, engine-tests, pty, acp, scripts (default: all of them).
want() { case " ${JEV_CHECK_STEPS:-all} " in *" all "* | *" $1 "*) return 0 ;; esac; return 1; }
if ! want pty && ! want acp; then
    pty=0
fi
if [ "$full" = 1 ]; then
    echo '==> Scope: every step'
else
    echo "==> Scope: what this branch changed (JEV_CHECK_ALL=1 runs every step)"
    echo "    engine: ${engine:-none}"
    echo "    terminal UX: $([ "$pty" = 1 ] && echo yes || echo no)"
fi
pkg_args() { for name in "$@"; do printf -- '-p %s ' "$name"; done; }
intersect_packages() {
    local wanted="$1" changed="$2" pkg c result=""
    for pkg in $wanted; do
        for c in $changed; do
            if [ "$pkg" = "$c" ]; then
                result="${result:+$result }$pkg"
                break
            fi
        done
    done
    printf '%s' "$result"
}

echo '==> Preparing hermetic environment'
unset JEV_API_KEY TYPESAFE_API_KEY DEEPSEEK_API_KEY OPENCODE_API_KEY GEMINI_API_KEY GOOGLE_API_KEY OATHBREAKER_API_KEY NANOGPT_API_KEY
unset GOOGLE_GENAI_USE_VERTEXAI GOOGLE_GENAI_USE_GCA CARGO_TARGET_DIR JEV_TRIAL
for name in ${!ANTHROPIC_@}; do
    unset "$name"
done
jev_check_tmp=$(mktemp -d)
trap 'rm -rf -- "$jev_check_tmp"' EXIT
export JEV_ROUTER_ENV="$jev_check_tmp/router.env"
export XDG_STATE_HOME="$jev_check_tmp/state"
touch "$JEV_ROUTER_ENV"
# No test may ask a real `agy` for its usage.
export JEV_GEMINI_USAGE=off
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

engine_packages="$engine"
engine_group_empty=0
if [ -n "${JEV_CHECK_PACKAGES:-}" ]; then
    if [ "$full" = 1 ]; then
        engine_packages="$JEV_CHECK_PACKAGES"
    else
        engine_packages=$(intersect_packages "$JEV_CHECK_PACKAGES" "$engine")
        if [ -z "$engine_packages" ]; then
            engine_group_empty=1
        fi
    fi
fi
# shellcheck disable=SC2086 # package lists are words on purpose
engine_args=$(pkg_args $engine_packages)
if [ "$engine_group_empty" = 1 ] && { want engine-clippy || want engine-tests; }; then
    echo '==> Engine crates: no packages in this group changed, skipped'
elif { [ "$full" = 1 ] || [ -n "$engine_packages" ]; } && { want engine-clippy || want engine-tests; }; then
  if want engine-clippy; then
    echo '==> Clippy'
    # shellcheck disable=SC2086
    if [ "${JEV_CHECK_CLIPPY:-}" = warn ]; then
        cargo clippy $engine_args --all-targets
    else
        cargo clippy $engine_args --all-targets -- -D warnings
    fi
  fi
  if want engine-tests; then
    echo '==> Rust tests'
    # shellcheck disable=SC2086
    if command -v cargo-nextest >/dev/null 2>&1; then
        if [ -n "${JEV_NEXTEST_PARTITION:-}" ]; then
            cargo nextest run $engine_args --partition "$JEV_NEXTEST_PARTITION" --no-tests=pass
        else
            cargo nextest run $engine_args
        fi
    else
        cargo test $engine_args
    fi
  fi
else
    echo '==> Engine crates: unchanged or not asked for, skipped'
fi

if [ "$fast" -eq 1 ]; then
    echo 'Gate passed (fast).'
    exit 0
fi

if [ "$pty" = 1 ]; then
    if want pty; then
        echo '==> Terminal UX tests'
        cargo build --bin code --bin delegate_mcp
        # The gate never trusts the pass cache: it does not see changes to the suite's own helpers.
        JEV_PTY_FRESH=1 cargo xtask pty
    fi
    if want acp; then
        echo '==> ACP agent test'
        cargo build --bin kael-acp
        cargo xtask acp-test
    fi
else
    echo '==> Terminal UX tests: engine unchanged, skipped'
fi

if want scripts; then
# The repository's own tooling (xtask/, its own small workspace): its tests stand in for the old
# scripts/test_*.py files, then the checks it runs over this repository.
echo '==> Tooling tests (xtask)'
cargo clippy --locked --manifest-path xtask/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path xtask/Cargo.toml
echo '==> Feature map'
cargo xtask feature-map
echo '==> Comment policy'
cargo xtask comment-policy --max "$(cat scripts/comment_baseline.txt)"
echo '==> Budget report'
cargo xtask budget
cargo xtask budget --root 'crates/*/*/src'
echo '==> Party web view parity test'
node --test crates/common/turn/web/party_view.test.mjs
if [ -d tests/architecture_baseline ]; then
    echo '==> Architecture baseline ratchet'
    cargo xtask arch-ratchet
fi

fi

if [ "$full" = 1 ]; then echo 'Gate passed (full).'; else echo 'Gate passed (scoped to this branch; CI on main runs every step).'; fi
