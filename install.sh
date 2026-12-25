#!/bin/bash
# Builds the desktop and installs it.
#
#   ./install.sh               build and install
#   ./install.sh --uninstall   remove it again, your settings stay
#
# PREFIX=/usr ./install.sh installs to /usr instead of /usr/local. For packages,
# DESTDIR=somewhere copies everything there, without sudo.
set -e
cd "$(dirname "$(readlink -f "$0")")"
prefix=${PREFIX:-/usr/local}
target=$DESTDIR$prefix
sudo=
[ -n "$DESTDIR" ] || [ "$(id -u)" = 0 ] || sudo=sudo
# Some login screens only look here.
sessions=$DESTDIR/usr/share/wayland-sessions

files=(
    "$target/bin/rusty-desktop"
    "$target/lib/systemd/user/rusty-desktop.target"
    "$target/share/icons/hicolor/scalable/apps/desktop-settings.svg"
    "$DESTDIR/usr/share/xdg-desktop-portal/rusty-desktop-portals.conf"
    "$sessions/rusty-desktop.desktop"
)
folders=("$target/lib/rusty-desktop" "$target/share/rusty-desktop")

if [ "$1" = --uninstall ]; then
    $sudo rm -f "${files[@]}"
    $sudo rm -rf "${folders[@]}"
    echo "Removed. Your settings are still in ~/.config/desktop."
    exit
fi

if [ "$(id -u)" = 0 ] && [ -z "$DESTDIR" ]; then
    echo "Please run this as a normal user, it asks for the password when it needs it."
    exit 1
fi
command -v cargo >/dev/null || { echo "Rust is missing, see https://rustup.rs"; exit 1; }
echo "Building. The first time, this takes a while."
cargo build --release --locked
cargo build --release --locked --manifest-path desktop/Cargo.toml

put() { $sudo install -Dm"$1" "$2" "$3"; }
parts=$target/lib/rusty-desktop
data=$target/share/rusty-desktop/cosmic
put 755 target/release/cosmic-comp "$parts/cosmic-comp"
put 755 desktop/target/release/taskbar "$parts/taskbar"
put 755 desktop/target/release/desktop-settings "$parts/desktop-settings"
put 644 data/keybindings.ron "$data/com.system76.CosmicSettings.Shortcuts/v1/defaults"
put 644 data/system_actions.ron "$data/com.system76.CosmicSettings.Shortcuts/v1/system_actions"
put 644 data/tiling-exceptions.ron \
    "$data/com.system76.CosmicSettings.WindowRules/v1/tiling_exception_defaults"
put 644 LICENSE "$target/share/rusty-desktop/LICENSE"
put 755 session/rusty-desktop "${files[0]}"
put 644 session/rusty-desktop.target "${files[1]}"
put 644 desktop/icons/desktop-settings.svg "${files[2]}"
put 644 session/rusty-desktop-portals.conf "${files[3]}"
entry=$(mktemp)
trap 'rm -f "$entry"' EXIT
sed "s|@PREFIX@|$prefix|" session/rusty-desktop.desktop >"$entry"
put 644 "$entry" "${files[4]}"
echo "Done. Log out and choose \"Rusty Desktop\" on the login screen,"
echo "or try it in a window first: $prefix/bin/rusty-desktop"
echo "If the login screen doesn't list it, restart the computer once."
