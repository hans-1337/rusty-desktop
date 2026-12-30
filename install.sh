#!/bin/bash
# Builds the desktop and installs it. The download from the releases on GitHub is
# built already, there it only installs.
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
    "$target/lib/systemd/system/rusty-battery.service"
    "$target/lib/systemd/system/rusty-battery-sleep.service"
)
folders=("$target/lib/rusty-desktop" "$target/share/rusty-desktop")

services=(rusty-battery.service rusty-battery-sleep.service)

if [ "$1" = --uninstall ]; then
    if [ -z "$DESTDIR" ] && [ -e "${files[5]}" ]; then
        # This also lets the computer choose the battery by itself again.
        $sudo systemctl disable --now "${services[@]}" || true
    fi
    $sudo rm -f "${files[@]}"
    $sudo rm -rf "${folders[@]}"
    echo "Removed. Your settings are still in ~/.config/desktop."
    exit
fi

if [ "$(id -u)" = 0 ] && [ -z "$DESTDIR" ]; then
    echo "Please run this as a normal user, it asks for the password when it needs it."
    exit 1
fi
if [ -e ready-made ]; then
    # Better now than at the next login.
    if [ -z "$DESTDIR" ]; then
        missing=$(ldd target/release/cosmic-comp desktop/target/release/* 2>&1 |
            grep -E "not found" | sort -u) || true
        if [ -n "$missing" ]; then
            printf 'Something is missing:\n%s\n' "$missing"
            echo "Please install what README.md lists, and update your system."
            exit 1
        fi
    fi
else
    command -v cargo >/dev/null || { echo "Rust is missing, see https://rustup.rs"; exit 1; }
    echo "Building. The first time, this takes a while."
    cargo build --release --locked
    cargo build --release --locked --manifest-path desktop/Cargo.toml
fi

put() { $sudo install -Dm"$1" "$2" "$3"; }
parts=$target/lib/rusty-desktop
data=$target/share/rusty-desktop/cosmic
put 755 target/release/cosmic-comp "$parts/cosmic-comp"
put 755 desktop/target/release/taskbar "$parts/taskbar"
put 755 desktop/target/release/desktop-settings "$parts/desktop-settings"
put 755 desktop/target/release/rusty-battery "$parts/rusty-battery"
put 755 session/rusty-update "$parts/rusty-update"
put 644 data/keybindings.ron "$data/com.system76.CosmicSettings.Shortcuts/v1/defaults"
put 644 data/system_actions.ron "$data/com.system76.CosmicSettings.Shortcuts/v1/system_actions"
put 644 data/tiling-exceptions.ron \
    "$data/com.system76.CosmicSettings.WindowRules/v1/tiling_exception_defaults"
put 644 LICENSE "$target/share/rusty-desktop/LICENSE"
put 644 session/rusty-desktop-mimeapps.list \
    "$target/share/rusty-desktop/applications/rusty-desktop-mimeapps.list"
put 755 session/rusty-desktop "${files[0]}"
put 644 session/rusty-desktop.target "${files[1]}"
put 644 desktop/icons/desktop-settings.svg "${files[2]}"
put 644 session/rusty-desktop-portals.conf "${files[3]}"
entry=$(mktemp)
trap 'rm -f "$entry"' EXIT
sed "s|@PREFIX@|$prefix|" session/rusty-desktop.desktop >"$entry"
put 644 "$entry" "${files[4]}"
# So that an update never brings back an older one.
sed -n 's/^version = "\(.*\)"/\1/p;T;q' desktop/Cargo.toml >"$entry"
put 644 "$entry" "$parts/version"
for index in 0 1; do
    sed "s|@PREFIX@|$prefix|" "session/${services[index]}" >"$entry"
    put 644 "$entry" "${files[5 + index]}"
done

# A service of the administrator may only run what others can't replace, so not
# from a folder in somebody's home.
is_safe() {
    local path=$1
    while [ "$(stat -c %u "$path")" = 0 ] && [ -z "$(find "$path" -maxdepth 0 -perm /022)" ]; do
        [ "$path" = / ] && return
        path=$(dirname "$path")
    done
    return 1
}

# Laptops with two batteries: changes over before one of them is empty. Only
# where the hardware lets us choose the battery, ThinkPads do.
shopt -s nullglob
batteries=(/sys/class/power_supply/BAT*/charge_behaviour)
if [ -z "$DESTDIR" ] && ! is_safe "$parts/rusty-battery"; then
    echo "The safe switch between two batteries stays off: others could change files in $parts."
    # Also one from an earlier installation.
    $sudo systemctl disable --now "${services[@]}" 2>/dev/null || true
elif [ -z "$DESTDIR" ] && [ ${#batteries[@]} -ge 2 ] &&
    ! grep -L force-discharge "${batteries[@]}" | grep -q .; then
    echo "This computer has two batteries. Turning on the safe switch between them."
    $sudo systemctl daemon-reload
    $sudo systemctl enable "${services[@]}"
    $sudo systemctl restart rusty-battery.service
fi

# Programs keep passwords and sign-ins in a password store. KDE's and GNOME's
# both work, one of them has to be there.
stores=(/usr/share/dbus-1/services /usr/local/share/dbus-1/services)
if [ -z "$DESTDIR" ] && ! grep -rqs "^Name=org.freedesktop.secrets" "${stores[@]}"; then
    echo "There is no password store, so many programs will forget that you signed in."
    if command -v pacman >/dev/null && [ -t 0 ]; then
        read -rp "Install gnome-keyring (small, without the rest of GNOME)? [Y/n] " answer
        case $answer in
            [nN]*) ;;
            *) sudo pacman -S --needed gnome-keyring || echo "That didn't work, please try it later." ;;
        esac
    else
        echo "Please install the package gnome-keyring."
    fi
fi
echo "Done. Log out and choose \"Rusty Desktop\" on the login screen,"
echo "or try it in a window first: $prefix/bin/rusty-desktop"
echo "If the login screen doesn't list it, restart the computer once."
