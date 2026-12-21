#!/usr/bin/env bash
# Trim the build output cargo leaves behind in target/, which only ever grows (it reached
# 130 GB on one machine).
#
#   scripts/prune-target.sh              prune this repo's target dirs: ./target, dashboard/native,
#                                        turnout and xtask
#   scripts/prune-target.sh --dry-run    only say what would be freed
#   scripts/prune-target.sh --days 7     keep what was used in the last 7 days (default 3)
#   scripts/prune-target.sh <dir>...     prune these target dirs instead
#
# What goes:
#   - the incremental data of a crate not built for DAYS days, and every session of the other
#     crates but the newest (cargo only ever reuses the newest);
#   - older builds in deps/ and build/ of something a newer build also covers, when only the
#     flags differ (a clippy, test or plain build of the same crate): the newest of each kind
#     stays, and so does any build used in the last DAYS days.
#
# Nothing here is needed for correctness: cargo rebuilds whatever is missing, so the cost of
# pruning too much is a slower next build, never a wrong one. A run is skipped while cargo or
# rustc is running. `scripts/land.sh` runs this after it lands a branch.
set -euo pipefail
cd "$(dirname "$0")/.."

dry=0
days=3
dirs=()
while [ $# -gt 0 ]; do
    case $1 in
        --dry-run) dry=1 ;;
        --days)
            days=${2:-}
            shift || true
            ;;
        -h | --help)
            sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//'
            exit 0
            ;;
        -*)
            echo "unknown option: $1" >&2
            exit 2
            ;;
        *) dirs+=("$1") ;;
    esac
    shift
done
case $days in '' | *[!0-9]*)
    echo '--days needs a whole number' >&2
    exit 2
    ;;
esac

if [ ${#dirs[@]} -eq 0 ]; then
    for d in target dashboard/native/target turnout/target xtask/target; do
        if [ -d "$d" ]; then dirs+=("$d"); fi
    done
fi
if [ ${#dirs[@]} -eq 0 ]; then
    echo 'no target directory here'
    exit 0
fi

if pgrep -x cargo >/dev/null 2>&1 || pgrep -x rustc >/dev/null 2>&1; then
    echo 'cargo or rustc is running: not pruning now' >&2
    exit 0
fi

# `stat` prints "<mtime> <path>" differently on GNU (Linux) and BSD (macOS).
if stat -c %Y . >/dev/null 2>&1; then
    mtimes() { xargs -0 stat -c '%Y %n'; }
else
    mtimes() { xargs -0 stat -f '%m %N'; }
fi
now=$(date +%s)

# The entries of deps/ or build/ ($1) that are an older build of something a newer entry
# covers, and were not used in the last $days days, one path per line. A build is every file
# sharing one 16-hex-digit hash in its name; its kind is lib (an rlib, rmeta or shared
# library), bin (an executable, e.g. a test) or other, and the newest build of each crate and
# kind is the one that stays.
stale_builds() {
    find "$1" -mindepth 1 -maxdepth 1 -print0 | mtimes | awk -v now="$now" -v days="$days" '
    {
        mt = $1 + 0
        path = substr($0, length($1) + 2)
        n = split(path, parts, "/")
        base = parts[n]
        name = ""; hash = ""; rest = ""
        i = 1
        while (i <= length(base)) {
            j = index(substr(base, i), "-")
            if (j == 0) break
            pos = i + j - 1
            k = pos + 1
            while (k <= length(base) && substr(base, k, 1) ~ /[0-9a-f]/) k++
            if (k - pos - 1 == 16 && (k > length(base) || substr(base, k, 1) == ".")) {
                name = substr(base, 1, pos - 1)
                hash = substr(base, pos + 1, 16)
                rest = substr(base, k)
                break
            }
            i = pos + 1
        }
        if (hash == "") next
        seen[hash] = 1
        if (rest ~ /\.(rlib|rmeta|so|dylib|a|dll)$/) {
            lib[hash] = 1
            libname[hash] = (name ~ /^lib/) ? substr(name, 4) : name
        } else {
            plainname[hash] = name
            if (rest == "") exe[hash] = 1
        }
        if (mt > newest[hash]) newest[hash] = mt
        files[hash] = files[hash] path "\n"
    }
    END {
        for (h in seen) {
            nm = (h in libname) ? libname[h] : plainname[h]
            cls = (h in lib) ? "lib" : ((h in exe) ? "bin" : "other")
            key = nm SUBSEP cls
            keyof[h] = key
            if (!(key in best) || newest[h] > best[key]) { best[key] = newest[h]; keep[key] = h }
        }
        for (h in seen) {
            if (keep[keyof[h]] == h) continue
            if (now - newest[h] < days * 86400) continue
            printf "%s", files[h]
        }
    }'
}

# The incremental sessions under $1 (an incremental/ dir) that cargo will not reuse.
stale_sessions() {
    local crate sessions newest s
    for crate in "$1"/*/; do
        crate=${crate%/}
        [ -d "$crate" ] || continue
        sessions=$(ls -1dt "$crate"/s-*/ 2>/dev/null | sed 's#/$##' || true)
        [ -n "$sessions" ] || continue
        newest=$(printf '%s\n' "$sessions" | head -n 1)
        if [ -n "$(find "$newest" -maxdepth 0 -mtime +"$days")" ]; then
            echo "$crate"
        else
            printf '%s\n' "$sessions" | tail -n +2 | while IFS= read -r s; do
                echo "$s"
                if [ -e "$s.lock" ]; then echo "$s.lock"; fi
            done
        fi
    done
}

kb_of() {
    tr '\n' '\0' <"$1" | xargs -0 du -sk 2>/dev/null | awk '{ s += $1 } END { print s + 0 }'
}

freed_kb=0
for t in "${dirs[@]}"; do
    if [ ! -f "$t/CACHEDIR.TAG" ] && [ ! -f "$t/.rustc_info.json" ]; then
        echo "$t: not a cargo target directory, skipped" >&2
        continue
    fi
    list=$(mktemp)
    while IFS= read -r inc; do
        stale_sessions "$inc" >>"$list"
    done < <(find "$t" -maxdepth 3 -type d -name incremental)
    while IFS= read -r d; do
        stale_builds "$d" >>"$list"
    done < <(find "$t" -maxdepth 3 -type d \( -name deps -o -name build \))
    sort -u "$list" -o "$list"
    entries=$(wc -l <"$list" | tr -d ' ')
    total_kb=$(du -sk "$t" | awk '{ print $1 }')
    stale_kb=$(kb_of "$list")
    printf '%s: %d MB, %d MB %s (%d entries)\n' "$t" $((total_kb / 1024)) $((stale_kb / 1024)) \
        "$([ "$dry" -eq 1 ] && echo 'would be freed' || echo 'freed')" "$entries"
    if [ "$dry" -eq 0 ] && [ "$entries" -gt 0 ]; then
        tr '\n' '\0' <"$list" | xargs -0 rm -rf
    fi
    freed_kb=$((freed_kb + stale_kb))
    rm -f "$list"
done
printf 'total: %d MB %s\n' $((freed_kb / 1024)) "$([ "$dry" -eq 1 ] && echo 'would be freed' || echo 'freed')"
