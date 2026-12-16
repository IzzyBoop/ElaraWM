#!/bin/sh
# Tests tools/trim-target.sh on a made-up target folder.
#
#   tools/test-trim-target.sh
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
trim="$root/tools/trim-target.sh"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
t="$work/target"
failures=0

fail() {
    echo "FAIL: $1" >&2
    failures=$((failures + 1))
}

# A build folder with a file and a fingerprint, everything dated DAYS days ago.
make_build() {
    mkdir -p "$1/fingerprint" "$1/out"
    : >"$1/fingerprint/invoked.timestamp"
    : >"$1/out/lib.rmeta"
    stamp=$(date -v-"$2"d +%Y%m%d%H%M.%S)
    find "$1" -exec touch -t "$stamp" {} +
}

# A file dated DAYS days ago.
make_file() {
    mkdir -p "$(dirname "$1")"
    : >"$1"
    touch -t "$(date -v-"$2"d +%Y%m%d%H%M.%S)" "$1"
}

setup() {
    rm -rf "$t"
    # Two builds of one package, 10 days apart: the older goes.
    make_build "$t/debug/build/elara/new1" 0
    make_build "$t/debug/build/elara/old1" 10
    # Builds 3 days apart: both stay.
    make_build "$t/debug/build/niri-config/aaa" 1
    make_build "$t/debug/build/niri-config/bbb" 4
    # A package's only build stays, however old.
    make_build "$t/debug/build/quote/only" 100
    # Profiles are separate: a newer release build does not make the debug one stale.
    make_build "$t/release/build/smithay/rel" 0
    make_build "$t/debug/build/smithay/dbg" 30
    # Incremental folders are grouped by crate name, hyphen-separated hash removed.
    make_build "$t/debug/incremental/niri_config-0new" 0
    make_build "$t/debug/incremental/niri_config-0old" 20
    make_build "$t/debug/incremental/actions-1abc" 50
    # What a release leaves at the top of the profile is never touched.
    make_file "$t/release/ElaraWM-0.1.0-arm64.zip" 60
    make_build "$t/release/ElaraWM.app/Contents" 60
    make_file "$t/release/elara" 60
    make_file "$t/debug/libelara.rlib" 60
}

exists() { [ -e "$t/$1" ] || fail "$2: $1 was deleted"; }
gone() { [ ! -e "$t/$1" ] || fail "$2: $1 was kept"; }

# A normal run.
setup
out=$("$trim" "$t")
case $out in *"deleted 2 old builds"*) ;; *) fail "run: unexpected summary: $out" ;; esac
gone debug/build/elara/old1 run
gone debug/incremental/niri_config-0old run
for p in debug/build/elara/new1 debug/build/niri-config/aaa debug/build/niri-config/bbb \
    debug/build/quote/only release/build/smithay/rel debug/build/smithay/dbg \
    debug/incremental/niri_config-0new debug/incremental/actions-1abc \
    release/ElaraWM-0.1.0-arm64.zip release/ElaraWM.app/Contents release/elara \
    debug/libelara.rlib; do
    exists "$p" run
done

# A second run has nothing left to do.
out=$("$trim" "$t")
case $out in *"nothing to trim"*) ;; *) fail "rerun: unexpected summary: $out" ;; esac

# A dry run lists the folders and deletes nothing.
setup
out=$("$trim" -n "$t")
case $out in *"would delete 2 old builds"*) ;; *) fail "dry run: unexpected summary: $out" ;; esac
case $out in *"debug/build/elara/old1"*) ;; *) fail "dry run: old1 not listed" ;; esac
exists debug/build/elara/old1 "dry run"
exists debug/incremental/niri_config-0old "dry run"

# A longer window keeps more.
setup
ELARA_TRIM_DAYS=15 "$trim" "$t" >/dev/null
exists debug/build/elara/old1 "15 days"
gone debug/incremental/niri_config-0old "15 days"

# A bad window is refused, and nothing is deleted.
setup
if ELARA_TRIM_DAYS=abc "$trim" "$t" >/dev/null 2>&1; then
    fail "bad days: accepted"
fi
exists debug/build/elara/old1 "bad days"

# A missing target folder is fine.
"$trim" "$work/nothing-here" >/dev/null || fail "missing folder: failed"

if [ "$failures" -ne 0 ]; then
    echo "test-trim-target: $failures failed" >&2
    exit 1
fi
echo "test-trim-target: all passed"
