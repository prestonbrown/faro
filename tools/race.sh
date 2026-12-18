#!/bin/bash
# usage (inside vdesk.sh only): race.sh <faro binary> <log> <cycles> [screenshot]
case $XDG_RUNTIME_DIR in *vdesk/run) ;; *) echo "refusing: not in the private display"; exit 1;; esac
B=$1; L=$2; N=$3
mkdir -p $XDG_CONFIG_HOME/faro; echo 'render_backend = "Default"' > $XDG_CONFIG_HOME/faro/faro.toml
cosmic-term > /dev/null 2>&1 & T1=$!; cosmic-term >/dev/null 2>&1 & T2=$!
RUST_LOG=debug $B daemon > $L 2>&1 & P=$!
trap 'kill $P $T1 $T2 2>/dev/null' EXIT
sleep 3; hit=0
if [ -n "$4" ]; then $B show --stay-open >/dev/null 2>&1; sleep 1.5; WAYLAND_DISPLAY=wayland-1 grim $4; $B hide >/dev/null 2>&1; sleep 0.3; fi
for i in $(seq 1 $N); do
  kill -0 $P 2>/dev/null || { echo "daemon died in cycle $((i-1))"; break; }
  n=$(grep -c 'wgpu surface' $L); $B show --stay-open >/dev/null 2>&1
  for t in $(seq 1 60); do [ $(grep -c 'wgpu surface' $L) -gt $n ] && { hit=$((hit+1)); break; }; sleep 0.005; done
  sleep 0.0$((i % 4)); $B hide >/dev/null 2>&1; sleep 0.03
done
sleep 0.5; kill -0 $P 2>/dev/null && echo "alive after $N cycles"
echo "cycles that reached creation: $hit, creations finished: $(grep -c 'using format' $L)"
grep -aE "panicked|Exiting|wl_display#|Critical|Adapter" $L | head -5
