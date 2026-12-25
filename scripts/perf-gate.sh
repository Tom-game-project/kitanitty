#!/bin/sh
# Compare the performance of the working tree with a base revision on this machine.
#
#   scripts/perf-gate.sh [BASE]        BASE defaults to HEAD
#
# Both sides run the same suites (src/perf.rs and tests/e2e.rs), alternating so that clock and
# thermal drift hits both. Fails when a metric's best run is slower than the base by more than
# LIMIT percent (default 10) and by more than 3 microseconds. Takes about a minute after building.
set -eu
cd "$(dirname "$0")/.."
base=${1:-HEAD} rounds=${ROUNDS:-5} limit=${LIMIT:-10}
work=$PWD/target/perf-gate
export SDL_VIDEODRIVER=offscreen SHELL=/bin/sh

rm -rf "$work/base-src"
mkdir -p "$work/base-src/tests"
git archive "$base" | tar -x -C "$work/base-src"
cp src/perf.rs "$work/base-src/src/perf.rs"
cp tests/e2e.rs "$work/base-src/tests/e2e.rs"
grep -q 'mod perf;' "$work/base-src/src/render.rs" ||
    printf '\n#[cfg(test)]\n#[path = "perf.rs"]\npub mod perf;\n' >>"$work/base-src/src/render.rs"

build() { # source directory, target directory, output file
    (cd "$1" && CARGO_TARGET_DIR=$2 cargo test --release --locked --no-run 2>&1) >"$3.log" ||
        { cat "$3.log" >&2; exit 1; }
    sed -n 's/.*Executable.*(\(.*\))$/\1/p' "$3.log" >"$3"
    [ "$(wc -l <"$3")" -eq 2 ] || { cat "$3.log" >&2; exit 1; }
}
build "$work/base-src" "$work/base" "$work/base.bins"
build "$PWD" "$work/new" "$work/new.bins"

rm -f "$work/base.txt" "$work/new.txt"
i=0
while [ $i -lt "$rounds" ]; do
    # Swap the order every round.
    if [ $((i % 2)) -eq 0 ]; then order="base new"; else order="new base"; fi
    for side in $order; do
        while read -r bin; do
            case $bin in */e2e-*) suite=perf_e2e ;; *) suite=perf_suite ;; esac
            "$bin" "$suite" --ignored --nocapture >"$work/run.log" 2>&1 ||
                { cat "$work/run.log" >&2; exit 1; }
            grep '^METRIC' "$work/run.log" >>"$work/$side.txt"
        done <"$work/$side.bins"
    done
    i=$((i + 1))
done

awk -v limit="$limit" '
    { if (!($2 in seen)) { seen[$2] = 1; names[++n] = $2 } }
    FNR == NR { if (!($2 in base) || $3 < base[$2]) base[$2] = $3; next }
    { if (!($2 in new) || $3 < new[$2]) new[$2] = $3 }
    END {
        printf "%-26s %12s %12s %9s\n", "metric (us, best run)", "base", "new", "change"
        for (i = 1; i <= n; i++) {
            m = names[i]
            if (!(m in base)) { printf "%-26s %12s %12.1f\n", m, "-", new[m]; continue }
            if (!(m in new)) { printf "%-26s missing\n", m; bad++; continue }
            change = (new[m] / base[m] - 1) * 100
            slow = change > limit && new[m] - base[m] > 3
            bad += slow
            printf "%-26s %12.1f %12.1f %+8.1f%%%s\n", m, base[m], new[m], change, slow ? "  REGRESSION" : ""
        }
        if (bad) { print bad " regression(s)"; exit 1 }
    }' "$work/base.txt" "$work/new.txt"
