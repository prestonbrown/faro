#!/bin/bash
# Runs a command in a private COSMIC session that shows nothing on the real desktop.
#
#   tools/vdesk.sh COMMAND...
#
# Faro needs COSMIC's Wayland protocols, so this nests cosmic-comp inside a `vdesk`
# (headless sway). The command gets its own Wayland socket, D-Bus bus, runtime dir
# and config. "$FARO_SHOT" FILE.png screenshots the virtual screen from inside it.
# FARO_VDESK picks the state directory, so several sessions can run at once.
V=${FARO_VDESK:-/tmp/faro-vdesk}
export VDESK_NAME=faro-$$
mkdir -p "$V"/{run,cfg,state,cache,data}; chmod 700 "$V/run"
rm -f "$V"/run/wayland-*

vdesk start || exit 1
trap '[ -n "$C" ] && kill $C 2>/dev/null; vdesk stop' EXIT
OUTER=$(vdesk sh sh -c 'echo "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY"')
BUS=$(vdesk sh sh -c 'echo "$DBUS_SESSION_BUS_ADDRESS"')

printf '#!/bin/sh\nXDG_RUNTIME_DIR=%s VDESK_NAME=%s exec vdesk shot "$1"\n' "$XDG_RUNTIME_DIR" "$VDESK_NAME" > "$V/shot"
chmod +x "$V/shot"

# The system bus path does not exist, so nothing inside can reach real services.
private=(env -i HOME="$HOME" USER="$USER" PATH="$PATH" LANG=en_US.UTF-8
  XDG_RUNTIME_DIR="$V/run" XDG_CONFIG_HOME="$V/cfg" XDG_STATE_HOME="$V/state" XDG_CACHE_HOME="$V/cache" XDG_DATA_HOME="$V/data"
  DBUS_SESSION_BUS_ADDRESS="$BUS" DBUS_SYSTEM_BUS_ADDRESS="unix:path=$V/run/none" FARO_SHOT="$V/shot" FARO_HIDDEN_SESSION=1)

"${private[@]}" WAYLAND_DISPLAY="$OUTER" COSMIC_BACKEND=winit RUST_LOG=info cosmic-comp > "$V/comp.log" 2>&1 & C=$!
for _ in $(seq 50); do
  W=$(ls "$V/run" | grep -E '^wayland-[0-9]+$' | head -1); [ -n "$W" ] && break; sleep 0.1
done
if [ -z "$W" ] || ! kill -0 $C 2>/dev/null; then
  echo "cosmic-comp failed, see $V/comp.log" >&2; tail -8 "$V/comp.log" | cut -c1-300 >&2; exit 1
fi
sleep 1
"${private[@]}" WAYLAND_DISPLAY="$W" "$@"
