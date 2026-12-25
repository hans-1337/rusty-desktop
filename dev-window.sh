#!/bin/bash
# Opens the desktop in a window, with the taskbar and a terminal, to try out changes.
# Build first with: cargo build
#              and: cargo build --manifest-path desktop/Cargo.toml
# Close the window to stop.
# Apps in the window have a message bus of their own, as after a real login.
# Otherwise, their notifications would appear on the desktop outside. To share
# the bus with that desktop anyway, start with DESKTOP_BUS=1.
# With SCREENS=2 there are two windows that behave like two monitors.
cd "$(dirname "$(readlink -f "$0")")" || exit 1
bin=$PWD/target/debug/cosmic-comp
taskbar=$PWD/desktop/target/debug/taskbar
run=$PWD/target/devrun
if [ -z "$DESKTOP_BUS" ]; then
    export DESKTOP_BUS=1
    mkdir -p "$run"
    export DESKTOP_OWN_BUS=1
    exec dbus-run-session -- "$PWD/dev-window.sh" "$@" 2>"$run/bus.log"
fi
own_bus=$DESKTOP_OWN_BUS
# Not for the apps: this script can also be started from inside the window.
export -n DESKTOP_BUS DESKTOP_OWN_BUS
[ -x "$bin" ] || { echo "Not built yet. Run: cargo build"; exit 1; }

# Use the shortcuts and window rules from this folder.
conf=$run/usr/share/cosmic
install -Dm644 data/keybindings.ron "$conf/com.system76.CosmicSettings.Shortcuts/v1/defaults"
install -Dm644 data/system_actions.ron "$conf/com.system76.CosmicSettings.Shortcuts/v1/system_actions"
install -Dm644 data/tiling-exceptions.ron "$conf/com.system76.CosmicSettings.WindowRules/v1/tiling_exception_defaults"
install -Dm644 -t "$run/usr/share/icons/hicolor/scalable/apps" desktop/icons/*.svg
mkdir -p "$run/state"
# The shortcuts run "taskbar ...".
export PATH=$(dirname "$taskbar"):$PATH
# "Shut down" and such in the Start menu do nothing in this window.
export DESKTOP_TEST=1

# Name and inode: an old socket's name can be reused.
sockets() { find "$XDG_RUNTIME_DIR" -maxdepth 1 -type s -name 'wayland-*' -printf '%f %i\n' | sort; }
before=$(sockets)

# Note: "cosmic-comp <app>" would start kiosk mode, which turns all shortcuts off.
backend=winit
[ "${SCREENS:-1}" -gt 1 ] && backend=x11
COSMIC_BACKEND=$backend COSMIC_X11_SCREENS=${SCREENS:-1} XDG_STATE_HOME=$run/state \
XDG_DATA_DIRS=$run/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share} \
RUST_LOG=${RUST_LOG:-warn} "$bin" >"$run/run.log" 2>&1 &
comp=$!
stop() {
    kill $comp 2>/dev/null
    # Helpers that were started over the own message bus don't notice its end.
    [ -n "$own_bus" ] || return
    for environ in $(grep -slzxF "DBUS_SESSION_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS" /proc/[0-9]*/environ); do
        helper=$(basename "$(dirname "$environ")")
        [ "$helper" = $$ ] || kill "$helper" 2>/dev/null
    done
}
trap stop EXIT

for _ in $(seq 100); do
    new=$(comm -13 <(echo "$before") <(sockets) | head -n1 | cut -d' ' -f1)
    [ -n "$new" ] && break
    kill -0 $comp 2>/dev/null || { echo "It stopped early, see $run/run.log"; exit 1; }
    sleep 0.1
done
[ -n "$new" ] || { echo "It did not start, see $run/run.log"; exit 1; }
echo "Running as $new"
sleep 1
export WAYLAND_DISPLAY=$new DISPLAY=''
if [ -x "$taskbar" ]; then
    "$taskbar" 2>"$run/taskbar.log" &
else
    echo "No taskbar, build it with: cargo build --manifest-path desktop/Cargo.toml"
fi
"${@:-kitty}" &
wait $comp
