#!/bin/bash
# usage: vdesk.sh <command...>; runs it inside a private cosmic-comp nested in headless sway (no screen, no input)
V=${FARO_VDESK:-/tmp/faro-vdesk}; mkdir -p $V/{run,cfg,state,cache,data}; chmod 700 $V/run
I=(env -i HOME=$HOME USER=$USER PATH=$PATH LANG=en_US.UTF-8 XDG_RUNTIME_DIR=$V/run XDG_CONFIG_HOME=$V/cfg XDG_STATE_HOME=$V/state XDG_CACHE_HOME=$V/cache XDG_DATA_HOME=$V/data DBUS_SESSION_BUS_ADDRESS=unix:path=$V/run/none DBUS_SYSTEM_BUS_ADDRESS=unix:path=$V/run/none)
rm -f $V/run/wayland-* $V/run/sway-ipc*
printf 'xwayland disable\noutput HEADLESS-1 resolution 1920x1080\ndefault_border none\n' > $V/sway.conf
sock(){ for t in $(seq 50); do W=$(cd $V/run && ls | grep -E '^wayland-[0-9]+$' | grep -vx "$1" | head -1); [ -n "$W" ] && return 0; sleep 0.1; done; return 1; }
"${I[@]}" WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 sway -c $V/sway.conf > $V/sway.log 2>&1 & X=$!
trap 'kill $C 2>/dev/null; sleep 0.3; kill $X 2>/dev/null' EXIT
sock none || { echo "sway failed"; tail -8 $V/sway.log; exit 1; }
OUTER=$W
"${I[@]}" WAYLAND_DISPLAY=$OUTER COSMIC_BACKEND=winit RUST_LOG=info cosmic-comp > $V/comp.log 2>&1 & C=$!
sock $OUTER && kill -0 $C || { echo "cosmic-comp failed"; tail -8 $V/comp.log | cut -c1-300; exit 1; }
sleep 1; echo "private compositor on $W inside $OUTER"
"${I[@]}" WAYLAND_DISPLAY=$W "$@"
