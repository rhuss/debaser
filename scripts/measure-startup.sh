#!/usr/bin/env bash
# Measure the startup time of `debaser --version` (SC-005, research R23).
#
# Usage: scripts/measure-startup.sh [binary] [reference-binary]
#
#   binary            the build to check (default: target/release/debaser)
#   reference-binary  optional second build measured the same way for comparison,
#                     for example the 0.1.x binary at dist/debaser; it is not checked
#
# Warm: hyperfine with warm-up runs, the binary and its pages already in the cache.
# Cold: the file cache is dropped before every run, with `sudo purge` on macOS and
# drop_caches on Linux, and each run is one hyperfine call. Both need sudo; the script
# asks for the password once at the start (sudo -v) and keeps the ticket alive while
# it runs. The cache is dropped by the script itself, not by hyperfine's --prepare:
# hyperfine runs that command without the terminal, where macOS's sudo ticket (kept
# per terminal) does not apply.
#
# Results: a summary on stdout, and hyperfine's JSON export in target/startup/.
# Exit status: 0 when warm is under 20 ms and cold under 100 ms (means), 1 when a
# limit is exceeded, 2 on usage or missing tools.

set -euo pipefail

WARM_LIMIT_MS=20
COLD_LIMIT_MS=100
WARM_RUNS=${WARM_RUNS:-200}
COLD_RUNS=${COLD_RUNS:-20}

usage() {
  sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
}

case "${1:-}" in
  -h | --help) usage ;;
esac
[ $# -le 2 ] || usage

binary=${1:-target/release/debaser}
reference=${2:-}

for tool in hyperfine jq; do
  command -v "$tool" >/dev/null || { echo "measure-startup: $tool is required" >&2; exit 2; }
done
for b in "$binary" ${reference:+"$reference"}; do
  [ -x "$b" ] || { echo "measure-startup: $b is not an executable file" >&2; exit 2; }
done

case "$(uname -s)" in
  Darwin) drop_caches() { sync && sudo purge; } ;;
  Linux) drop_caches() { sync && echo 3 | sudo tee /proc/sys/vm/drop_caches >/dev/null; } ;;
  *) echo "measure-startup: cold starts are only supported on macOS and Linux" >&2; exit 2 ;;
esac

out_dir=target/startup
mkdir -p "$out_dir"

# Ask for the password once, then keep the ticket fresh in the background.
sudo -v
( while true; do sudo -n -v 2>/dev/null; sleep 30; done ) &
keepalive=$!
trap 'kill "$keepalive" 2>/dev/null || true' EXIT

# stat_ms <json-file> <mean|stddev|min|max> -> wall-clock milliseconds, one decimal.
# hyperfine 1.x puts the values on the result, 2.x under summary.time_wall_clock.
stat_ms() {
  jq -r --arg f "$2" \
    '.results[0] | (.summary.time_wall_clock // .) | .[$f] * 10000 | round / 10' "$1"
}
mean_ms() { stat_ms "$1" mean; }
stddev_ms() { stat_ms "$1" stddev; }
range_ms() { echo "$(stat_ms "$1" min)..$(stat_ms "$1" max)"; }

measure() { # measure <label> <binary>
  local label=$1 bin=$2
  hyperfine --shell=none --warmup 20 --runs "$WARM_RUNS" \
    --export-json "$out_dir/$label-warm.json" --style basic \
    "$bin --version" >&2
  local runs=$out_dir/$label-cold-runs i
  rm -rf "$runs" && mkdir -p "$runs"
  echo "Benchmark: $bin --version, cold ($COLD_RUNS runs, caches dropped before each)" >&2
  for i in $(seq "$COLD_RUNS"); do
    drop_caches || { echo "measure-startup: dropping the file cache failed" >&2; exit 2; }
    hyperfine --shell=none --runs 1 --style none \
      --export-json "$runs/$i.json" "$bin --version" >/dev/null
    printf '  run %2d: %s ms\n' "$i" "$(mean_ms "$runs/$i.json")" >&2
  done
  # One result in hyperfine 1.x's layout: mean, sample stddev, min, max, times (s).
  jq -s --arg cmd "$bin --version" '
    [.[] | .results[0] | (.summary.time_wall_clock // .) | .mean] as $t
    | ($t | add / length) as $m
    | { results: [ { command: $cmd, times: $t, mean: $m, min: ($t | min), max: ($t | max),
        stddev: (if ($t | length) > 1
                 then ([$t[] | (. - $m) * (. - $m)] | add / (($t | length) - 1) | sqrt)
                 else 0 end) } ] }' "$runs"/*.json >"$out_dir/$label-cold.json"
}

# The floor: what starting any process costs on this machine.
hyperfine --shell=none --warmup 20 --runs "$WARM_RUNS" \
  --export-json "$out_dir/floor-warm.json" --style basic /usr/bin/true >&2

measure checked "$binary"
[ -z "$reference" ] || measure reference "$reference"

warm=$(mean_ms "$out_dir/checked-warm.json")
cold=$(mean_ms "$out_dir/checked-cold.json")

echo
echo "machine:  $(uname -sm), $(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -r)"
echo "binary:   $binary ($("$binary" --version))"
printf '%-9s %10s %10s %16s %8s\n' "" "mean ms" "stddev" "range ms" "limit"
printf '%-9s %10s %10s %16s %8s\n' warm "$warm" "$(stddev_ms "$out_dir/checked-warm.json")" \
  "$(range_ms "$out_dir/checked-warm.json")" "<$WARM_LIMIT_MS"
printf '%-9s %10s %10s %16s %8s\n' cold "$cold" "$(stddev_ms "$out_dir/checked-cold.json")" \
  "$(range_ms "$out_dir/checked-cold.json")" "<$COLD_LIMIT_MS"
printf '%-9s %10s %10s %16s\n' floor "$(mean_ms "$out_dir/floor-warm.json")" \
  "$(stddev_ms "$out_dir/floor-warm.json")" "$(range_ms "$out_dir/floor-warm.json")"
echo "(floor: warm /usr/bin/true, the cost of starting any process here)"
if [ -n "$reference" ]; then
  echo "reference: $reference ($("$reference" --version))"
  printf '%-9s %10s %10s %16s\n' warm "$(mean_ms "$out_dir/reference-warm.json")" \
    "$(stddev_ms "$out_dir/reference-warm.json")" "$(range_ms "$out_dir/reference-warm.json")"
  printf '%-9s %10s %10s %16s\n' cold "$(mean_ms "$out_dir/reference-cold.json")" \
    "$(stddev_ms "$out_dir/reference-cold.json")" "$(range_ms "$out_dir/reference-cold.json")"
fi

status=0
awk -v v="$warm" -v l="$WARM_LIMIT_MS" 'BEGIN { exit !(v < l) }' ||
  { echo "measure-startup: warm start $warm ms is not under $WARM_LIMIT_MS ms" >&2; status=1; }
awk -v v="$cold" -v l="$COLD_LIMIT_MS" 'BEGIN { exit !(v < l) }' ||
  { echo "measure-startup: cold start $cold ms is not under $COLD_LIMIT_MS ms" >&2; status=1; }
[ "$status" -ne 0 ] || echo "SC-005 met: warm $warm ms < $WARM_LIMIT_MS ms, cold $cold ms < $COLD_LIMIT_MS ms"
exit "$status"
