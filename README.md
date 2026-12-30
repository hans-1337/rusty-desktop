# Rusty Desktop

A light desktop for Linux, written in Rust. It behaves like Windows 10 and 11: a taskbar, a Start
menu, windows that snap to halves and corners. It doesn't need KDE or GNOME, and every part can be
replaced by another program.

![A live wallpaper, widgets and rexplorer](docs/apps.png)
![All windows and desktops at a glance with Win+Tab](docs/overview.png)
![Dark mode with the Start menu](docs/dark.png)
![Light mode with the taskbar on the left side](docs/light-left.png)
![Settings: the look of the lock screen](docs/lock-screen.png)
![Settings: arranging the Start menu](docs/start-menu.png)

> **This is an early version.** It is developed on Arch Linux and hasn't been used on many computers
> yet. Keep your current desktop installed until you know that this one
> works for you.

## What it can do

- **Taskbar** on any side of the screen. Drag its items to where you want them. It can float, hide,
  or be only as long as needed.
- **Start menu** in three styles: Heritage with two columns, Mosaic with tiles, Horizon with a grid.
  Drag its parts to where you want them and save the result as your own style. Right-click an app to
  pin it to the taskbar or to put it on the desktop. The logo on the Start button can be that of your
  Linux, the squares, or any picture.
- **Animations** for windows, menus and the lock screen: fade, zoom, slide, bounce or none, as fast as
  you like
- **Files and folders on the desktop**. Drag them around or into a folder, copy, paste, rename and
  delete them with the usual keys. What is deleted goes to the trash.
- **Widgets** on the desktop: clock, calendar, processor with memory and disk, battery. And **live
  wallpapers** that move, some with a clock in them, drawn by the desktop itself, or your own video
  (with `ffmpeg`). On battery, they stand still if you want.
- **Pop-ups** when the volume, brightness, keyboard light or microphone changes, with sounds that you can
  choose, also your own
- **All windows at a glance** with Win + Tab: live pictures of them, and workspaces to carry them to
- **Night light** in the evening or always, and dark mode in the evening
- **Clipboard history** with Win + V. It is never saved to the disk.
- **Screenshots** like on Windows: a part, a window or the whole screen, with a delay, to the clipboard or
  to a file
- **Right-click menu** of the desktop, where you choose what is in it: also your own commands
- **Several monitors**: drag icons from one to another, and choose the main one in Settings → Displays.
  Icons, widgets, Start, notifications and games open there. If a monitor is off for a while, its icons
  wait on the main one and go back afterwards.
- **Windows** with Windows 11 style title bars. Win + arrow keys snap them to halves and corners.
- **Status icons**: volume and microphone, Wi-Fi, Bluetooth, keyboard layout, battery and performance,
  background apps such as Steam or Discord
- **Lock and sleep** after some time, with other times on battery. The lock screen is
  [Rusty Lock](https://github.com/hans-1337/rusty-lock), which can also be your login screen. Settings
  has a page for its look, from nearly empty to full of widgets.
- **Two batteries**, as in some ThinkPads: changes over to the other one before the first is empty. See
  below.
- **Touchscreen**: tap, scroll and drag with a finger. A long press is a right-click.
- **Laptop or not**: battery, touchpad and similar things only show up where they exist
- **Notifications** with buttons, a list, do not disturb, and rules for each app
- **Phone**: scan a code and send photos and files in both directions, without an app
- **Settings** for all of that and for wallpaper, colors, displays, mouse and touchpad, sound, battery
  health and charge limit, language, time and users. Also:
  - Icon, pointer and font packs: choose the downloaded file, the rest happens by itself
  - Mobile hotspot, VPN (WireGuard and OpenVPN) and printers
  - Disks and USB sticks: what takes space, open, eject, erase
  - Your own keyboard shortcuts, default apps, startup apps, and what is running right now
- **Its own apps**, each with its own page in Settings as soon as it is installed. They work on other
  desktops as well.
- English and Czech

## The apps

| App | What it is |
| --- | --- |
| [rex](https://github.com/hans-1337/rex) | Terminal with tabs and splits |
| [rexplorer](https://github.com/hans-1337/rexplorer) | File explorer that also works without a mouse |
| [rzip](https://github.com/hans-1337/rzip) | Packs and unpacks archives |
| [rcode](https://github.com/hans-1337/rcode) | Code editor for all languages, without AI and telemetry |
| [Allpack](https://github.com/hans-1337/allpack) | One package manager for every Linux |
| [Rusty Lock](https://github.com/hans-1337/rusty-lock) | Lock screen and login screen |

None of them is needed, and other programs can have such a page too: it is one file,
[like this one](https://github.com/hans-1337/rzip/blob/main/share/rusty-desktop/apps/rzip.toml), in
`share/rusty-desktop/apps`.

## A whole new computer

[arch.sh](arch.sh) installs Arch Linux together with Rusty Desktop, the login screen, all of my apps
and the drivers. It needs a computer with UEFI and a cable or Wi-Fi.

1. Save your files somewhere else. Formatting a partition **erases** everything on it.
2. Put the [Arch Linux image](https://archlinux.org/download/) on a USB stick, turn Secure Boot off
   in the firmware settings (BIOS), and start the computer from the stick.
3. For Wi-Fi, type `iwctl station wlan0 connect "Name of the Wi-Fi"`. A cable just works.
4. Prepare the disk. `lsblk` shows how it is called, here it is `/dev/nvme0n1`. In
   `cfdisk /dev/nvme0n1`, make a boot partition of 1 GB with the type *EFI System*, one for swap if you
   want (type *Linux swap*), and one for the rest. Then format and mount them:

```bash
mkfs.fat -F 32 /dev/nvme0n1p1          # boot. Leave this out if Windows starts from it as well!
mkswap /dev/nvme0n1p2                  # swap
swapon /dev/nvme0n1p2
mkfs.ext4 /dev/nvme0n1p3               # the rest
mount /dev/nvme0n1p3 /mnt
mount --mkdir /dev/nvme0n1p1 /mnt/boot
```

5. Start the script and tell it where the partitions are mounted:

```bash
curl -LO https://github.com/hans-1337/rusty-desktop/raw/main/arch.sh
bash arch.sh /mnt
```

The script never formats anything. It checks the partitions, finds out if this is a desktop or a laptop
and which graphics card it has, and asks for the users and their passwords, the language and the
keyboard. It starts to install when you type `yes` at the end.

If you want, it also installs Steam, yay and the kernel for games with
[Easy Anti-Cheat v2](https://wiki.cachyos.org/configuration/easy_anti_cheat/). That one needs a TPM 2.0
and Secure Boot, so there are a few steps left to do afterwards. They are in a file on the new desktop.

## Install

On an up-to-date Arch Linux, there is nothing to build. These libraries are needed:

```bash
sudo pacman -S --needed libinput libdisplay-info seatd mesa pixman libxkbcommon fontconfig xorg-xwayland
```

These are for the taskbar and the Settings app. What is missing just doesn't show up:

```bash
sudo pacman -S --needed libpulse networkmanager bluez upower power-profiles-daemon noto-fonts breeze-icons kitty xdg-utils shared-mime-info xdg-desktop-portal-gtk
```

Then download it, check that it arrived complete, and install it:

```bash
curl -LO https://github.com/hans-1337/rusty-desktop/releases/latest/download/rusty-desktop-x86_64.tar.gz
curl -LO https://github.com/hans-1337/rusty-desktop/releases/latest/download/SHA256SUMS
sha256sum -c SHA256SUMS && tar -xzf rusty-desktop-x86_64.tar.gz
./rusty-desktop-x86_64/install.sh
```

Later, a notification tells you after logging in when there is a new version, and **Update** installs it.
You can also run `rusty-desktop --update`. To find out, the desktop asks GitHub for the newest version at
every startup and sends nothing about you. Settings → System → About turns that off.

On other systems, or to change something, build it yourself. That takes a while the first time and
also needs [Rust](https://rustup.rs), a C compiler and git:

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
| Terminal               | rex, kitty, foot, Alacritty, Ghostty, WezTerm        |
| File manager           | rexplorer, Dolphin, Nautilus, Thunar, Nemo, PCManFM        |
| Lock screen            | Rusty Lock, swaylock, hyprlock, gtklock, waylock |
| Screenshots            | grim + slurp, Flameshot                         |
| Administrator password | polkit-gnome, hyprpolkitagent, lxqt-policykit   |

If a program crashes, it is started again. If it doesn't work at all, the built-in part comes back.
The terminal and the file manager are programs of their own. Without a file manager, folders open in the
terminal.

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

The Start menu. A style is only a list of parts and a few numbers. To get a style as it was, click it in
Settings, or keep only `style` and `pinned` in this section:

```toml
[start]
style = "mosaic"                # or "heritage", "horizon", or the name of your own
side = ["space", "user", "documents", "settings", "power"]
middle = ["apps", "pinned"]
```

Animations. `speed` is in percent:

```toml
[animations]
on = true
speed = 100
windows = "zoom"                # or "fade", "slide", "bounce", "none"
menus = "slide"
lock = "fade"
```

To suggest one more program in Settings, add a line to [`modules.rs`](desktop/src/modules.rs).

## Two batteries

Some laptops turn off when one battery is empty, although the other one is full. If yours has two and
its driver can choose between them, `install.sh` starts a small service, `rusty-battery`, that changes
over at 20 %. If that doesn't work on your laptop, it shuts the computer down properly at 3 %.

Try it once, without the cable and with both batteries above 15 %: **Settings → Battery and performance →
Try it**. There, you can also change when it changes over.

## Saved passwords

Apps such as browsers keep your sign-ins in a password store. The desktop starts the one that is
installed, for example KWallet or GNOME Keyring. If there is none, apps may sign you out after every
restart, so `install.sh` offers to install GNOME Keyring, which is small.

## Shortcuts

| Keys                    | What they do                                 |
| ----------------------- | -------------------------------------------- |
| Win                     | Start menu                                   |
| Win + arrow keys        | Snap, maximize or minimize the window        |
| Win + Tab               | All windows and workspaces                   |
| Win + V                 | What was copied before                       |
| Win + D                 | Show the desktop                             |
| Win + I                 | Settings                                     |
| Win + N                 | Notifications                                |
| Win + T                 | Terminal                                     |
| Win + L, Win + Esc      | Lock the screen                              |
| Win + Space             | Next keyboard layout                         |
| Alt + Tab               | Switch windows                               |
| Print, Win + Shift + S  | Screenshot of a part                         |
| Alt + Print             | Screenshot of the window                     |
| Win + Print             | Screenshot of the whole screen               |
| Enter, F2, Delete       | Open, rename or delete what is selected on the desktop |
| Ctrl + C, X, V, A, Z    | Copy, cut, paste, select everything, undo, also there |

Add your own in **Settings → Desktop → Keyboard shortcuts**. The ones above are in
[`data/keybindings.ron`](data/keybindings.ron) and [`data/system_actions.ron`](data/system_actions.ron).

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
