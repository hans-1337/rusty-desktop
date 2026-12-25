# Rusty Desktop

A light desktop for Linux, written in Rust. It behaves like Windows 10 and 11: a taskbar, a Start
menu, windows that snap to halves and corners. It doesn't need KDE or GNOME, and every part can be
replaced by another program.

![Dark mode with the Start menu](docs/dark.png)
![Light mode with the taskbar on the left side](docs/light-left.png)

> **This is an early version.** It is developed on Arch Linux and hasn't been used on many computers
> yet. Keep your current desktop installed until you know that this one
> works for you.

## What it can do

- **Taskbar** on any side of the screen. Drag its items to where you want them. It can float, hide,
  or be only as long as needed.
- **Start menu** with search, pinned apps, a grid or a list. Right-click an app to pin it to the
  taskbar or to put it on the desktop. The logo on the Start button can be that of your Linux, the
  squares, or any picture.
- **Files and folders on the desktop**. Drag them around or into a folder, and right-click to open,
  rename or delete them. What is deleted goes to the trash.
- **Right-click menu** of the desktop, where you choose what is in it: also your own commands
- **Windows** with Windows 11 style title bars. Win + arrow keys snap them to halves and corners.
- **Status icons**: volume and microphone, Wi-Fi, Bluetooth, keyboard layout, battery and performance,
  background apps such as Steam or Discord
- **Lock and sleep** after some time, with other times on battery. The lock screen is
  [Rusty Lock](https://github.com/hans-1337/rusty-lock), which can also be your login screen.
- **Touchscreen**: tap, scroll and drag with a finger. A long press is a right-click.
- **Notifications** with buttons, a list, do not disturb, and rules for each app
- **Settings** for all of that and for wallpaper, colors, displays, mouse and touchpad, sound, battery
  health and charge limit, language, time and users
- English and Czech

## Install

You need [Rust](https://rustup.rs) and a few libraries. On Arch Linux:

```bash
sudo pacman -S --needed base-devel rustup git libinput libdisplay-info seatd mesa libxkbcommon xorg-xwayland
```

These are for the taskbar and the Settings app. What is missing just doesn't show up:

```bash
sudo pacman -S --needed libpulse networkmanager bluez upower power-profiles-daemon noto-fonts breeze-icons kitty xdg-utils shared-mime-info xdg-desktop-portal-gtk
```

Then build and install it. The first time, this takes a while:

```bash
git clone https://github.com/hans-1337/rusty-desktop
cd rusty-desktop
./install.sh
```

To lock the screen, also install [Rusty Lock](https://github.com/hans-1337/rusty-lock), or one of the
other lock screens below.

Log out and choose **Rusty Desktop** on the login screen. To have a look first, run `rusty-desktop`
inside your current desktop: it opens in a window.

If the login screen doesn't list it, restart the computer once. Some login screens, such as Ly, only
look for new desktops when they start.

`./install.sh --uninstall` removes it again.

## Use other programs

Open **Settings → Modules** and choose what does what. It suggests the programs you have installed,
and any other command works as well.

| Part                   | For example                                     |
| ---------------------- | ----------------------------------------------- |
| Taskbar                | Waybar, Ironbar, sfwbar, nwg-panel              |
| Start menu             | Fuzzel, Wofi, Rofi, Tofi, nwg-drawer            |
| Notifications          | Mako, Dunst, SwayNotificationCenter, Fnott      |
| Wallpaper              | swaybg, hyprpaper, wpaperd, awww                |
| Terminal               | kitty, foot, Alacritty, Ghostty, WezTerm        |
| File manager           | Dolphin, Nautilus, Thunar, Nemo, PCManFM        |
| Lock screen            | Rusty Lock, swaylock, hyprlock, gtklock, waylock |
| Screenshots            | grim + slurp, Flameshot                         |
| Administrator password | polkit-gnome, hyprpolkitagent, lxqt-policykit   |

If a program crashes, it is started again. If it doesn't work at all, the built-in part comes back.
There is no built-in screenshot tool or file manager yet, so these need one of the programs above. Without a file manager, folders open in the terminal.

The same in `~/.config/desktop/settings.toml`, where changes apply right away:

```toml
[modules]
taskbar = "waybar"
start = "fuzzel"
notifications = "mako"          # or "default", or "off"
wallpaper = 'swaybg -m fill -i "$WALLPAPER"'
also_start = ["nm-applet"]      # starts together with the desktop
```

A command has to stay open, so leave out options such as `--daemon`.

The menu of the desktop is also in `settings.toml`. It is easier to change in **Settings → Desktop**:

```toml
[desktop_menu]
on = true
items = [
    "new-folder", "sort-icons", "line", "terminal", "settings",
    { app = "firefox" },
    { name = "Update", command = "kitty sudo pacman -Syu" },
]
```

The times for locking and sleep, in minutes. `0` means never:

```toml
[idle]
lock_before_sleep = true

[idle.on_battery]
screen_off = 5
lock = 5
sleep = 15
```

To suggest one more program in Settings, add a line to [`modules.rs`](desktop/src/modules.rs).

## Shortcuts

| Keys                    | What they do                                 |
| ----------------------- | -------------------------------------------- |
| Win                     | Start menu                                   |
| Win + arrow keys        | Snap, maximize or minimize the window        |
| Win + N                 | Notifications                                |
| Win + T                 | Terminal                                     |
| Win + Esc               | Lock the screen                              |
| Win + Space             | Next keyboard layout                         |
| Alt + Tab               | Switch windows                               |
| Print                   | Screenshot                                   |
| Enter, F2, Delete       | Open, rename or delete the file that was clicked on the desktop |

They are in [`data/keybindings.ron`](data/keybindings.ron) and
[`data/system_actions.ron`](data/system_actions.ron).

## Change it

| Folder                                                             | What is in it                        |
| ------------------------------------------------------------------ | ------------------------------------ |
| [`desktop/src/bin/taskbar`](desktop/src/bin/taskbar)               | Taskbar, Start menu, notifications, desktop icons |
| [`desktop/src/bin/desktop-settings`](desktop/src/bin/desktop-settings) | The Settings app                 |
| [`desktop/src`](desktop/src)                                       | What both of them share              |
| [`src`](src)                                                       | The window manager, based on cosmic-comp |

```bash
cargo build
cargo build --manifest-path desktop/Cargo.toml
./dev-window.sh
```

This opens the desktop in a window. Tests run with `cargo test --manifest-path desktop/Cargo.toml`.

## Credits and license

The window manager is a modified version of
[cosmic-comp](https://github.com/pop-os/cosmic-comp), which System76 and its contributors make for the
[COSMIC desktop](https://system76.com/cosmic). Their work is what this project stands on, and their
commits are part of its history. It is built with [Smithay](https://github.com/Smithay/smithay). This
project is not affiliated with System76.

Everything is licensed under the [GNU General Public License 3.0](LICENSE).
