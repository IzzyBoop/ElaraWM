#!/bin/sh
# Deletes builds that cargo has left behind and will not use again.
#
#   tools/trim-target.sh               # trims target/
#   tools/trim-target.sh -n            # only lists what it would delete
#   tools/trim-target.sh [-n] DIR      # trims DIR instead of target/
#
# Cargo never removes an old build of a package from the target folder. Every version bump,
# toolchain change, or change of flags compiles each crate afresh under a new hash, and the
# old copy stays. For ElaraWM that adds up to tens of gigabytes within a few releases.
#
# For each package in each profile (debug, release), this keeps every build made within
# ELARA_TRIM_DAYS (7 by default) of that package's newest build there, and deletes the rest.
# A package's newest build is always kept, however old. Only the per-build folders under
# <profile>/build/<package>/ and <profile>/incremental/ are touched. The release zips,
# ElaraWM.app, and the binaries at the top of each profile are left alone. Deleting a
# build that turns out to be needed only costs a recompile.
set -eu

dry_run=
if [ "${1:-}" = -n ]; then
    dry_run=1
    shift
fi
root=$(cd "$(dirname "$0")/.." && pwd)
target=${1:-"$root/target"}
days=${ELARA_TRIM_DAYS:-7}
case $days in
    '' | *[!0-9]*)
        echo "trim-target: ELARA_TRIM_DAYS must be a whole number of days" >&2
        exit 1
        ;;
esac
keep_within=$((days * 86400))

if [ ! -d "$target" ]; then
    exit 0
fi

# When a build last changed: the newest of the folder, what is in it, and its fingerprint
# files, which cargo rewrites each time it compiles the build.
last_changed() {
    find "$1" -maxdepth 2 -exec stat -f %m {} + | sort -n | tail -n 1
}

# Reads "group<TAB>folder" lines and prints the folders that are more than $keep_within
# seconds older than the newest folder of their group.
stale() {
    while IFS="$(printf '\t')" read -r group dir; do
        printf '%s\t%s\t%s\n' "$group" "$(last_changed "$dir")" "$dir"
    done | awk -F '\t' -v keep="$keep_within" '
        { group[NR] = $1; time[NR] = $2; dir[NR] = $3
          if (!($1 in newest) || $2 > newest[$1]) newest[$1] = $2 }
        END { for (i = 1; i <= NR; i++)
                  if (time[i] < newest[group[i]] - keep) print dir[i] }'
}

list=$(mktemp)
trap 'rm -f "$list"' EXIT

for profile in "$target"/*/; do
    profile=${profile%/}
    # <profile>/build/<package>/<hash>/: the package is the group.
    if [ -d "$profile/build" ]; then
        for dir in "$profile"/build/*/*/; do
            [ -d "$dir" ] || continue
            dir=${dir%/}
            package=${dir%/*}
            printf '%s\t%s\n' "build:$profile:${package##*/}" "$dir"
        done
    fi
    # <profile>/incremental/<crate>-<hash>/: the crate is the group.
    if [ -d "$profile/incremental" ]; then
        for dir in "$profile"/incremental/*/; do
            [ -d "$dir" ] || continue
            dir=${dir%/}
            name=${dir##*/}
            printf '%s\t%s\n' "incremental:$profile:${name%-*}" "$dir"
        done
    fi
done | stale >"$list"

count=$(wc -l <"$list" | tr -d ' ')
if [ "$count" -eq 0 ]; then
    echo "trim-target: nothing to trim"
    exit 0
fi
kib=$(tr '\n' '\0' <"$list" | xargs -0 du -sk | awk '{ s += $1 } END { print s + 0 }')
size=$(awk -v k="$kib" 'BEGIN {
    if (k >= 1048576) printf "%.1f GB", k / 1048576; else printf "%.0f MB", k / 1024 }')

if [ -n "$dry_run" ]; then
    cat "$list"
    echo "trim-target: would delete $count old builds ($size)"
else
    tr '\n' '\0' <"$list" | xargs -0 rm -rf
    echo "trim-target: deleted $count old builds ($size)"
fi
