#!/bin/bash
# Memory gate: runs the release daemon in the hidden COSMIC session (tools/vdesk.sh), reads its
# /proc/PID/smaps_rollup while hidden, open, and hidden again after show/hide cycles, and checks
# the budgets in docs/memory.md. Never touches the live desktop.
#
#   tools/memory-check.sh [BINARY]       (BACKEND=Software|Default picks render_backend)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bin=$(realpath "${1:-$here/../target/release/faro}")
if [ -z "${FARO_HIDDEN_SESSION:-}" ]; then
  [ -x "$bin" ] || { echo "memory-check: no binary at $bin (cargo build --release --features page-out-test)" >&2; exit 2; }
  exec "$here/vdesk.sh" env BACKEND="${BACKEND:-Software}" CYCLES="${CYCLES:-20}" IDLE="${IDLE:-20}" BUDGET_RSS_MB="${BUDGET_RSS_MB:-40}" PAGEOUT="${PAGEOUT:-1}" SMAPS="${SMAPS:-}" "$0" "$bin"
fi

backend=${BACKEND:-Software}
cycles=${CYCLES:-20}
work=$(mktemp -d "${XDG_RUNTIME_DIR}/faro-mem.XXXXXX")
log=$work/daemon.log
mkdir -p "$XDG_CONFIG_HOME/faro"
echo "render_backend = \"$backend\"" > "$XDG_CONFIG_HOME/faro/faro.toml"
cosmic-term > /dev/null 2>&1 & t1=$!
cosmic-term > /dev/null 2>&1 & t2=$!
FARO_TEST_PAGEOUT=${PAGEOUT:-1} RUST_LOG=info "$bin" daemon > "$log" 2>&1 & pid=$!
trap 'kill $pid $t1 $t2 2>/dev/null; rm -rf "$work"' EXIT
sleep 6

field() { awk -v f="$1:" '$1 == f { print $2 }' "/proc/$pid/smaps_rollup"; }
mb() { awk -v k="$1" 'BEGIN { printf "%.1f", k / 1024 }'; }
snapshot() {
  printf '%-34s RSS %6s MB  anon %6s MB  swap %5s MB  threads %s\n' "$1" "$(mb "$(field Rss)")" \
    "$(mb "$(field Anonymous)")" "$(mb "$(field Swap)")" "$(ls "/proc/$pid/task" | wc -l)"
}
show() { "$bin" show --stay-open > /dev/null 2>&1; }
hide() { "$bin" hide > /dev/null 2>&1; }

echo "memory-check: backend $backend, daemon pid $pid"
snapshot "hidden, never opened"
hidden_rss=$(field Rss)
show; sleep 1.5; snapshot "open (first show)"; hide; sleep 0.8
snapshot "hidden after first close"
warm_anon=$(field Anonymous)
for _ in $(seq "$cycles"); do show; sleep 0.4; hide; sleep 0.4; done
snapshot "hidden after $cycles cycles"
final_anon=$(field Anonymous)
final_rss=$(field Rss)
idle=${IDLE:-20}
sleep "$idle"
snapshot "hidden, idle $idle s"
idle_rss=$(field Rss)
show; sleep 1; hide; sleep 0.5

# Push every page out as long swap pressure would, then show: the wake that matters.
kill -USR1 $pid; sleep 2
grep -q "paged out for the test" "$log" || { echo "memory-check: the binary has no page-out hook (build with --features page-out-test)" >&2; exit 2; }
snapshot "hidden, paged out"
paged_rss=$(field Rss)
show; sleep 1.5; hide; sleep 0.5
paged_first=$(grep -o 'first frame [0-9.]* ms' "$log" | tail -n 1 | awk '{ print $3 }')
echo "first frame after page-out (PAGEOUT=${PAGEOUT:-1}): $paged_first ms"

if [ -n "${SMAPS:-}" ]; then
  echo "largest mappings by RSS (kB):"
  awk '/^[0-9a-f]+-[0-9a-f]+ / { name = $6 ? $6 : "[anon]" } $1 == "Rss:" { rss[name] += $2 } $1 == "Anonymous:" { anon[name] += $2 }
    END { for (n in rss) printf "%8d rss %8d anon  %s\n", rss[n], anon[n], n }' "/proc/$pid/smaps" | sort -rn | head -${SMAPS}
fi

frames=$(grep -o 'first frame [0-9.]* ms' "$log" | head -n $((cycles + 2)) | awk '{ print $3 }')
n=$(echo "$frames" | wc -l)
sorted=$(echo "$frames" | sort -n)
p95=$(echo "$sorted" | awk -v n="$n" 'NR == int(n * 0.95 + 0.999) { print }')
last=$(grep -o 'first frame [0-9.]* ms' "$log" | sed -n "$((cycles + 2))p" | awk '{ print $3 }')
echo "first frame: n=$n median $(echo "$sorted" | awk -v n="$n" 'NR == int((n + 1) / 2)') p95 $p95 max $(echo "$sorted" | tail -1) ms; after idle $last ms"

fail=0
check() { if awk -v v="$1" -v lim="$2" 'BEGIN { exit !(v < lim) }'; then echo "ok   $3"; else echo "FAIL $3"; fail=1; fi; }
check "$final_rss" $((${BUDGET_RSS_MB:-40} * 1024)) "hidden RSS after the cycles $(mb "$final_rss") MB < ${BUDGET_RSS_MB:-40} MB"
check "$idle_rss" $((${BUDGET_RSS_MB:-40} * 1024)) "hidden RSS after the idle $(mb "$idle_rss") MB < ${BUDGET_RSS_MB:-40} MB"
check "$((final_anon - warm_anon))" 2048 "anonymous grew $(mb "$((final_anon - warm_anon))") MB over $cycles cycles < 2 MB"
check "$p95" 100 "first frame p95 ${p95} ms < 100 ms"
check "$paged_first" 150 "first frame after page-out ${paged_first} ms < 150 ms"
check "$last" 150 "first frame after the idle ${last} ms < 150 ms"
exit $fail
