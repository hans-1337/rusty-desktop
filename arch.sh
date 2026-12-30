#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-only
#
# Installs Arch Linux with Rusty Desktop and all of its apps. Start the computer
# from the Arch Linux USB stick, connect it to the internet, and run:
#
#   curl -LO https://github.com/hans-1337/rusty-desktop/raw/main/arch.sh
#   bash arch.sh
#
# First it only asks questions. Nothing changes on the disk before you type "yes"
# at the end, except if you change the partitions yourself in cfdisk.
set -euo pipefail

github=https://github.com/hans-1337
apps=(rex rexplorer rzip rcode)
new=/mnt
log=/tmp/arch-install.log
# The key that CachyOS signs its packages with, for the kernel for games.
cachyos_key=882DCFE48E2051D48E2562ABF3B607488DB35A47
esp_type=c12a7328-f81f-11d2-ba4b-00a0c93ec93b
temporary_rule=$new/etc/sudoers.d/zz-installing

# The answers to the questions. An empty one means no.
layouts="" boot="" root="" swap="" keep_boot="" host="" zone=""
want_eac="" want_steam="" want_aur=""

packages=(
    # The system
    base base-devel linux linux-firmware sof-firmware alsa-ucm-conf wireless-regdb
    networkmanager openssh dosfstools e2fsprogs efibootmgr smartmontools
    # What Rusty Desktop needs
    libinput libdisplay-info seatd mesa pixman libxkbcommon fontconfig xorg-xwayland xorg-xrdb
    libpulse bluez bluez-utils upower power-profiles-daemon polkit greetd gnome-keyring
    noto-fonts noto-fonts-cjk noto-fonts-emoji breeze-icons
    xdg-utils xdg-user-dirs xdg-desktop-portal-gtk shared-mime-info desktop-file-utils
    pipewire pipewire-alsa pipewire-jack pipewire-pulse wireplumber rtkit gst-plugin-pipewire ffmpeg
    # Programs
    firefox kitty git github-cli nano vim htop fastfetch wget rustup cmake just
)

step=
title() {
    step=$*
    printf '\n\e[1;36m== %s\e[0m\n' "$*"
}
note() { printf '   %s\n' "$*"; }
warn() { printf '\e[1;33m   %s\e[0m\n' "$*"; }
stop() {
    printf '\n\e[1;31m%s\e[0m\n' "$*" >&2
    exit 1
}
in_new() { arch-chroot "$new" "$@"; }

# ---------------------------------------------------------------- Questions

# ask VARIABLE "Question" "default" 'what it has to look like' "help"
ask() {
    local answer
    while true; do
        read -rp "$2${3:+ [$3]}: " answer
        answer=${answer:-$3}
        if [[ $answer =~ $4 ]]; then break; fi
        warn "$5"
    done
    printf -v "$1" %s "$answer"
}

# yes_no "Question" y
yes_no() {
    local answer hint="y/N"
    if [ "$2" = y ]; then hint="Y/n"; fi
    while true; do
        read -rp "$1 [$hint]: " answer
        case ${answer:-$2} in
            [yY] | [yY][eE][sS]) return 0 ;;
            [nN] | [nN][oO]) return 1 ;;
        esac
        warn "Please type y or n."
    done
}

# ask_password VARIABLE "whose"
ask_password() {
    local first second
    while true; do
        IFS= read -rsp "Password for $2 (it stays invisible): " first
        echo
        if [ -z "$first" ]; then
            warn "It can't be empty."
            continue
        fi
        IFS= read -rsp "The same again: " second
        echo
        if [ "$first" = "$second" ]; then break; fi
        warn "They are different, please try again."
    done
    printf -v "$1" %s "$first"
}

info() { lsblk -dnro "$2" "$1"; }
size_of() { lsblk -dnbro SIZE "$1"; }

disk_of() { echo "/dev/$(info "$1" PKNAME)"; }

# The disk that Arch Linux was started from. It can copy itself to the memory, so
# the USB stick doesn't have to look busy.
find_stick() {
    local id
    id=$(sed -n 's/.*archisosearchuuid=\([^ ]*\).*/\1/p' /proc/cmdline)
    stick=$(lsblk -pnro PKNAME,NAME,UUID | awk -v id="$id" 'id != "" && $NF == id {print $1; exit}')
}

# The partitions that nobody uses right now. Encrypted ones that are open and
# parts of a RAID have something below them.
find_partitions() {
    local name kind
    partitions=()
    while read -r name kind; do
        [ "$kind" = part ] || continue
        [ "$(disk_of "$name")" != "$stick" ] || continue
        [ "$(lsblk -nro NAME "$name" | wc -l)" = 1 ] || continue
        [ -z "$(lsblk -nro MOUNTPOINTS "$name" | tr -d '[:space:]')" ] || continue
        partitions+=("$name")
    done < <(lsblk -pnro NAME,TYPE)
}

# describe PARTITION: its size, what is on it, and on which disk it is
describe() {
    printf '%8s  %-12s %-16s %s' "$(info "$1" SIZE)" "$(info "$1" FSTYPE)" "$(lsblk -dno LABEL "$1")" \
        "$(lsblk -dno MODEL,TRAN "$(disk_of "$1")" | tr -s ' ')"
}

show_partitions() {
    local index
    echo
    printf '   %3s  %-16s %8s  %-12s %-16s %s\n' "" Partition Size Contains Name Disk
    for index in "${!partitions[@]}"; do
        printf '   %3s  %-16s %s\n' "$((index + 1))" "${partitions[index]}" "$(describe "${partitions[index]}")"
    done
    echo
}

# pick VARIABLE "Question" "default": the number of a partition, 0 for none
pick() {
    local number
    while true; do
        ask number "$2" "$3" '^[0-9]{1,3}$' "Please type a number from the list."
        number=$((10#$number))
        if [ "$number" = 0 ] && [ "$3" = 0 ]; then
            printf -v "$1" %s ""
            return
        fi
        if [ "$number" -ge 1 ] && [ "$number" -le ${#partitions[@]} ]; then break; fi
        warn "Please type a number from the list."
    done
    printf -v "$1" %s "${partitions[number - 1]}"
}

show_disks() { lsblk -po NAME,SIZE,FSTYPE,LABEL,MOUNTPOINTS,MODEL "$@"; }

change_partitions() {
    local disk disks
    title "Partitions"
    find_stick
    note "You need these partitions on a GPT disk:"
    note "  boot   1 GB            type \"EFI System\""
    note "  swap   like your RAM   type \"Linux swap\" (you can leave it out)"
    note "  root   the rest        type \"Linux filesystem\", for everything else"
    echo
    show_disks
    echo
    while yes_no "Create or change partitions now?" n; do
        mapfile -t disks < <(lsblk -dpnro NAME,TYPE | awk -v stick="$stick" '$2 == "disk" && $1 != stick {print $1}')
        ask disk "Which disk? (${disks[*]})" "" '^/dev/[a-z0-9]+$' "It looks like /dev/nvme0n1 or /dev/sda."
        if [[ " ${disks[*]} " != *" $disk "* ]]; then
            warn "There is no disk $disk."
            continue
        fi
        cfdisk "$disk" || warn "cfdisk ended with an error."
        udevadm settle
        show_disks "$disk"
    done
}

choose_partitions() {
    local gb=1000000000
    change_partitions
    find_partitions
    [ ${#partitions[@]} -ge 2 ] || stop "There have to be at least two free partitions: boot and root."
    while true; do
        show_partitions
        pick boot "Number of the boot partition" ""
        pick root "Number of the root partition (everything on it gets erased)" ""
        pick swap "Number of the swap partition, 0 for none" 0
        if [ "$boot" = "$root" ] || [ "$boot" = "$swap" ] || [ "$root" = "$swap" ]; then
            warn "Each one has to be a different partition."
        elif [ "$(size_of "$boot")" -lt $((gb / 2)) ]; then
            warn "The boot partition is too small. Two kernels need 500 MB, better 1 GB."
        elif [ "$(size_of "$root")" -lt $((gb * 20)) ]; then
            warn "The root partition is too small. It needs 20 GB, better much more."
        elif [ "$(info "$boot" PTTYPE)" != gpt ]; then
            stop "The disk of $boot has an old partition table (MBR). It has to be GPT."
        else
            break
        fi
    done
    ask_keep_boot
}

# Other systems, like Windows, can start from the same partition.
ask_keep_boot() {
    local folder name found="" default=n free arch=
    keep_boot=
    [ "$(info "$boot" FSTYPE)" = vfat ] || return 0
    folder=$(mktemp -d)
    mount -o ro "$boot" "$folder"
    while read -r name; do
        found+="$name "
        case ${name,,} in
            # An earlier Arch Linux leaves these.
            boot | systemd | linux) ;;
            *) default=y ;;
        esac
    done < <(find "$folder/EFI" -mindepth 1 -maxdepth 1 -type d -printf '%f\n' 2>/dev/null || true)
    free=$(($(df --output=avail -B1 "$folder" | tail -1) / 1000000))
    if [ -e "$folder/vmlinuz-linux" ]; then arch=1; fi
    umount "$folder"
    rmdir "$folder"
    [ -n "$found" ] || return 0
    echo
    note "Something can already start from the boot partition: $found"
    note "Windows is called Microsoft here. Keep it if you still want to use another system."
    if [ -n "$arch" ]; then
        warn "There is a kernel of another Arch Linux, too. It gets replaced either way, so if you"
        warn "still need that Arch Linux, stop here with Ctrl+C and use another boot partition."
    fi
    yes_no "Keep what is there?" "$default" || return 0
    keep_boot=1
    [ "$free" -ge 400 ] || stop "Only $free MB are free on $boot, and the kernels need 400 MB. \
Make some space or another boot partition. Nothing was changed."
}

ask_users() {
    local name full password names=" "
    # Users of the new system that the USB stick doesn't have.
    local reserved=" greeter rtkit avahi cups colord geoclue flatpak brltty saned "
    title "Users"
    note "The first user is the administrator."
    users=() full_names=() passwords=() admins=()
    while true; do
        ask name "Name to log in with (small letters)" "" '^[a-z_][a-z0-9_-]{0,30}$' \
            "Only small letters, numbers, - and _, and a letter first."
        if getent passwd "$name" >/dev/null || getent group "$name" >/dev/null ||
            [[ "$names$reserved" == *" $name "* ]]; then
            warn "This name is already taken."
            continue
        fi
        ask full "Full name (or nothing)" "" '^[^:,=]*$' "It can't have a : , or = in it."
        ask_password password "$name"
        names+="$name "
        users+=("$name") full_names+=("$full") passwords+=("$password")
        if [ ${#users[@]} = 1 ] || yes_no "Is $name an administrator, too?" n; then
            admins+=(1)
        else
            admins+=("")
        fi
        yes_no "Add another user?" n || break
    done
    root_password=
    note "Administrators use their own password, so root doesn't need one."
    if yes_no "Set a password for root anyway?" n; then ask_password root_password root; fi
}

ask_system() {
    local choice zones=/usr/share/zoneinfo
    title "This computer"
    ask host "Name of the computer" arch '^[a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?$' \
        "Only letters, numbers and - in the middle."
    ask choice "Language: 1 English, 2 Czech" 1 '^[12]$' "Please type 1 or 2."
    language=english locale=en_US.UTF-8
    if [ "$choice" = 2 ]; then language=czech locale=cs_CZ.UTF-8; fi
    while true; do
        ask zone "Time zone" Europe/Prague '^[A-Za-z0-9_+-]+(/[A-Za-z0-9_+-]+)*$' "It looks like Europe/Prague."
        if [ -f "$zones/$zone" ]; then break; fi
        warn "There is no time zone $zone. In another terminal (Alt+F2): ls $zones/Europe"
    done
}

# Before the passwords: they are typed with this keyboard.
ask_keyboard() {
    title "Keyboard"
    note "For example us, cz, de or cz,us. With two of them, both Shift keys together switch."
    while true; do
        ask layouts "Keyboard layouts" us '^[a-z]{2,8}(,[a-z]{2,8}){0,3}$' "It looks like us or cz,us."
        case $layouts in
            cz,us*) keymap=cz-us-qwertz ;;
            cz*) keymap=cz-qwertz ;;
            gb*) keymap=uk ;;
            *) keymap=${layouts%%,*} ;;
        esac
        if localectl list-keymaps | grep -x "$keymap" >/dev/null; then break; fi
        if yes_no "There is no text keyboard \"$keymap\". Use $layouts anyway, and us for text?" n; then
            keymap=us
            break
        fi
    done
    loadkeys "$keymap" 2>/dev/null || true
}

ask_extras() {
    title "Extras"
    note "Games with the new Easy Anti-Cheat (EAC v2) only start with a kernel that is signed"
    note "with a key Epic trusts. CachyOS makes one. It becomes a second entry in the boot"
    note "menu, you keep using the normal kernel for everything else."
    if yes_no "Install the kernel for EAC v2?" y; then want_eac=1; else want_eac=; fi
    if yes_no "Install Steam?" y; then want_steam=1; else want_steam=; fi
    note "These come from the AUR, where users share recipes that Arch doesn't check."
    if yes_no "Install yay, Claude and Grayjay from the AUR?" y; then want_aur=1; else want_aur=; fi
}

confirm() {
    local index answer
    title "Summary"
    if [ -n "$keep_boot" ]; then
        note "boot   the files stay   $boot $(describe "$boot")"
    else
        warn "boot   GETS ERASED      $boot $(describe "$boot")"
    fi
    warn "root   GETS ERASED      $root $(describe "$root")"
    if [ -n "$swap" ]; then warn "swap   GETS ERASED      $swap $(describe "$swap")"; fi
    note "name   $host, $language, $zone, keyboard $layouts"
    for index in "${!users[@]}"; do
        note "user   ${users[index]}${admins[index]:+ (administrator)}"
    done
    note "extras ${want_eac:+kernel for EAC v2, }${want_steam:+Steam, }${want_aur:+yay, Claude and Grayjay}"
    echo
    read -rp "Type yes to erase these partitions and install: " answer
    [ "$answer" = yes ] || stop "Nothing was installed."
}

# ------------------------------------------------------------- Installation

# What goes wrong here doesn't stop the rest: optional "Name" command...
problems=()
optional() {
    local name=$1 result
    shift
    title "$name"
    # In a shell of its own that stops at the first error. With "if" or "||"
    # around it, bash would carry on after errors.
    set +e
    (
        set -e
        "$@"
    )
    result=$?
    set -e
    rm -f "$temporary_rule"
    if [ $result != 0 ]; then
        warn "That didn't work: $name"
        problems+=("$name")
    fi
}

prepare_disks() {
    local number
    title "Preparing the partitions"
    # The firmware only finds the boot partition with the right type.
    if [ "$(info "$boot" PARTTYPE)" != "$esp_type" ]; then
        number=$(cat "/sys/class/block/${boot##*/}/partition")
        sfdisk --part-type "$(disk_of "$boot")" "$number" "$esp_type"
        udevadm settle
    fi
    if [ -z "$keep_boot" ]; then mkfs.fat -F 32 -n BOOT "$boot"; fi
    mkfs.ext4 -F -q "$root"
    mount "$root" "$new"
    # Only root may read it: there is a secret for random numbers on it.
    mount --mkdir -o umask=0077 "$boot" "$new/boot"
    # From an earlier Arch Linux. pacman doesn't replace files that it doesn't know.
    rm -f "$new"/boot/{intel,amd}-ucode.img
    if [ -n "$swap" ]; then
        mkswap "$swap"
        swapon "$swap"
    fi
}

# Adds what this hardware needs to the packages.
detect_hardware() {
    local cards
    cards=$(lspci | grep -Ei 'vga|3d|display' || true)
    drivers32=()
    if grep -q GenuineIntel /proc/cpuinfo; then packages+=(intel-ucode); fi
    if grep -q AuthenticAMD /proc/cpuinfo; then packages+=(amd-ucode); fi
    if [[ $cards == *Intel* ]]; then
        packages+=(vulkan-intel intel-media-driver libva-intel-driver vpl-gpu-rt)
        drivers32+=(lib32-vulkan-intel)
    fi
    if [[ $cards == *"[AMD"* ]]; then
        packages+=(vulkan-radeon)
        drivers32+=(lib32-vulkan-radeon)
    fi
    if [[ $cards == *NVIDIA* ]]; then
        # The names of the chips since the GTX 16 and RTX 20.
        if [[ $cards =~ NVIDIA\ Corporation\ (TU|GA|AD|GB)[0-9] ]]; then
            packages+=(nvidia-open nvidia-utils libva-nvidia-driver)
            drivers32+=(lib32-nvidia-utils)
        else
            warn "This NVIDIA card is too old for the driver in Arch. It gets the free one (nouveau)."
            packages+=(vulkan-nouveau)
            drivers32+=(lib32-vulkan-nouveau)
        fi
    fi
    if [ ${#drivers32[@]} = 0 ]; then drivers32=(lib32-vulkan-swrast); fi
}

install_system() {
    title "Downloading and installing Arch Linux. This takes a while."
    timedatectl set-ntp true || true
    # An older USB stick doesn't know the newest keys yet.
    systemctl start pacman-init.service 2>/dev/null || true
    pacman -Sy --noconfirm --needed archlinux-keyring

    # These have to be there before the kernel gets installed.
    mkdir -p "$new/etc"
    {
        echo "KEYMAP=$keymap"
        echo "XKBLAYOUT=$layouts"
        echo "XKBMODEL=pc105"
        if [[ $layouts == *,* ]]; then echo "XKBOPTIONS=grp:shifts_toggle"; fi
    } >"$new/etc/vconsole.conf"
    pacstrap -K "$new" "${packages[@]}"
    # pacman doesn't stop when the boot partition is full.
    if ! [ -s "$new/boot/vmlinuz-linux" ] || ! in_new lsinitcpio /boot/initramfs-linux.img >/dev/null; then
        echo "The kernel didn't arrive on $boot completely. Is it full?"
        df -h "$new/boot"
        return 1
    fi
    genfstab -U "$new" >>"$new/etc/fstab"
}

set_up_system() {
    title "Language, time and name"
    ln -sf "/usr/share/zoneinfo/$zone" "$new/etc/localtime"
    in_new hwclock --systohc || true
    sed -i "s/^#\(en_US.UTF-8 UTF-8\)/\1/; s/^#\($locale UTF-8\)/\1/" "$new/etc/locale.gen"
    in_new locale-gen
    echo "LANG=$locale" >"$new/etc/locale.conf"
    echo "$host" >"$new/etc/hostname"
    sed -i 's/^#\(Color\)$/\1/' "$new/etc/pacman.conf"

    # What new users start with.
    local between='","'
    mkdir -p "$new/etc/skel/.config/desktop"
    {
        echo "language = \"$language\""
        echo
        echo "[keyboard]"
        # cz,us gets ["cz","us"]
        echo "layouts = [\"${layouts//,/$between}\"]"
        if [[ $layouts == *,* ]]; then echo 'options = "grp:shifts_toggle"'; fi
    } >"$new/etc/skel/.config/desktop/settings.toml"
}

create_users() {
    local index name
    title "Creating the users"
    install -dm750 "$new/etc/sudoers.d"
    echo "%wheel ALL=(ALL:ALL) ALL" | install -m440 /dev/stdin "$new/etc/sudoers.d/10-wheel"
    for index in "${!users[@]}"; do
        name=${users[index]}
        # shellcheck disable=SC2086 # two words: -G wheel
        in_new useradd -m -s /bin/bash -c "${full_names[index]}" ${admins[index]:+-G wheel} "$name"
        # Not as an argument: everybody can see those.
        printf '%s:%s\n' "$name" "${passwords[index]}" | in_new chpasswd
        note "$name"
    done
    if [ -n "$root_password" ]; then
        printf 'root:%s\n' "$root_password" | in_new chpasswd
    else
        in_new passwd -l root
    fi
    unset passwords root_password
}

install_boot_menu() {
    local id number old
    title "Boot menu"
    in_new bootctl install --variables=no
    # Tell the firmware where it is. In here, bootctl can't find out the partition.
    id=$(info "$boot" PARTUUID)
    number=$(cat "/sys/class/block/${boot##*/}/partition")
    while read -r old; do
        efibootmgr --quiet --delete-bootnum --bootnum "$old"
    done < <(efibootmgr | sed -n "/Linux Boot Manager.*$id/Is/^Boot\([0-9A-F]\{4\}\).*/\1/p")
    efibootmgr --quiet --create --disk "$(disk_of "$boot")" --part "$number" \
        --label "Linux Boot Manager" --loader '\EFI\systemd\systemd-bootx64.efi'
    printf 'default arch.conf\ntimeout 3\nconsole-mode max\neditor no\n' >"$new/boot/loader/loader.conf"
    mkdir -p "$new/boot/loader/entries"
    cat >"$new/boot/loader/entries/arch.conf" <<END
title   Arch Linux
linux   /vmlinuz-linux
initrd  /initramfs-linux.img
options root=UUID=$(blkid -s UUID -o value "$root") rw
END
}

# The Wi-Fi that this USB stick is connected to.
copy_wifi() {
    local file name key target
    for file in /var/lib/iwd/*.psk; do
        [ -e "$file" ] || continue
        name=$(basename "$file" .psk)
        key=$(sed -n 's/^PreSharedKey=\([0-9a-f]\{64\}\)$/\1/p' "$file")
        [[ $name =~ ^[A-Za-z0-9_.\ -]+$ && -n $key ]] || continue
        target="$new/etc/NetworkManager/system-connections/$name.nmconnection"
        install -m600 /dev/null "$target"
        printf '[connection]\nid=%s\ntype=wifi\n\n[wifi]\nssid=%s\n\n' "$name" "$name" >"$target"
        printf '[wifi-security]\nkey-mgmt=wpa-psk\npsk=%s\n' "$key" >>"$target"
    done
}

get() { curl -fL --retry 5 --retry-all-errors -o "$1" "$2"; }

# install_project NAME: its newest release from GitHub, if it arrived complete
install_project() {
    local from=$github/$1/releases/latest/download file
    mkdir -p "$work/$1"
    for file in "$1-x86_64.tar.gz" SHA256SUMS; do get "$work/$1/$file" "$from/$file"; done
    (cd "$work/$1" && sha256sum -c SHA256SUMS)
    tar -xzf "$work/$1/$1-x86_64.tar.gz" -C "$work/$1"
    DESTDIR=$new "$work/$1/$1-x86_64/install.sh"
}

install_allpack() {
    get "$work/allpack.sh" https://raw.githubusercontent.com/hans-1337/allpack/main/install.sh
    DESTDIR=$new sh "$work/allpack.sh"
}

# as_user command...: as the first user. After allow_sudo, sudo doesn't ask for the
# password, because nobody is there to type it. That always gets removed again.
as_user() { in_new runuser -u "${users[0]}" -- env HOME="/home/${users[0]}" "$@"; }
allow_sudo() {
    echo "${users[0]} ALL=(ALL:ALL) NOPASSWD: ALL" | install -m440 /dev/stdin "$temporary_rule"
}

turn_on_services() {
    title "Login screen and services"
    allow_sudo
    as_user /usr/local/bin/rusty-lock-login on
    rm -f "$temporary_rule"
    in_new systemctl enable NetworkManager.service bluetooth.service power-profiles-daemon.service \
        systemd-timesyncd.service systemd-boot-update.service fstrim.timer
    # The safe switch between two batteries, only for laptops where it works.
    if [ "$(cat /sys/class/power_supply/BAT*/charge_behaviour 2>/dev/null | grep -c force-discharge)" -ge 2 ]; then
        in_new systemctl enable rusty-battery.service rusty-battery-sleep.service
    fi
}

install_steam() {
    sed -i '/^#\[multilib\]$/,/^#Include/s/^#//' "$new/etc/pacman.conf"
    in_new pacman -Syu --noconfirm --needed "${drivers32[@]}" ttf-liberation steam
}

# CachyOS is the last source in the list, so everything that Arch has comes from
# Arch.
add_cachyos() {
    in_new pacman-key --recv-keys "$cachyos_key" --keyserver hkps://keyserver.ubuntu.com
    in_new pacman-key --lsign-key "$cachyos_key"
    cat >>"$new/etc/pacman.conf" <<'END'

# Only for the kernel for Easy Anti-Cheat. Keep it the last one: then, everything
# that Arch Linux has comes from Arch Linux.
[cachyos]
SigLevel = Required DatabaseOptional
Server = https://cdn77.cachyos.org/repo/$arch/$repo
Server = https://mirror.cachyos.org/repo/$arch/$repo
END
    # Brings new keys, and takes back old ones.
    in_new pacman -Sy --noconfirm --needed cachyos-keyring
}

# Everything that can be done now. The rest does eac-setup after the first start,
# because it needs changes in the firmware settings.
install_eac() {
    local cache=/var/cache/rusty-eac file
    add_cachyos
    # Only two scripts of this package. The rest of it would change many settings
    # of the system. pacman checks the signature.
    mkdir -p "$new$cache"
    in_new pacman -Swdd --noconfirm --cachedir "$cache" cachyos-settings
    for file in eac-setup eac-status; do
        in_new sh -c "bsdtar -xOf $cache/cachyos-settings-*.pkg.tar.zst usr/bin/$file" \
            >"$new/usr/local/bin/$file"
        chmod 755 "$new/usr/local/bin/$file"
        bash -n "$new/usr/local/bin/$file"
    done
    rm -rf "${new:?}$cache"
    in_new pacman -S --noconfirm --needed sbctl sbsigntools tpm2-tools \
        cachyos-eac-signing-key linux-cachyos-eac
    write_eac_guide
}

write_eac_guide() {
    local desktop="/home/${users[0]}/Desktop"
    in_new install -d -o "${users[0]}" -g "${users[0]}" "$desktop"
    cat >"$new$desktop/Easy Anti-Cheat.txt" <<'END'
Games with Easy Anti-Cheat v2
=============================

The kernel for it is installed. Your computer still has to prove that nobody
changed it. That is set up once, and only you can do it.

1. Open the firmware settings (BIOS):

       systemctl reboot --firmware-setup

   - Turn on the TPM 2.0. It can be called Security Chip, fTPM or PTT.
   - Turn on VT-d (Intel) or IOMMU (AMD).
   - Put Secure Boot into "Setup Mode". It can also be called "Reset to Setup
     Mode" or "Clear all Secure Boot keys". Leave Secure Boot itself off for now.

   If Windows is on this computer as well and uses BitLocker, find its recovery
   key first. Windows can ask for it afterwards.

2. Start Arch Linux, open a terminal, and run:

       sudo eac-setup

3. Open the firmware settings again and turn Secure Boot on.

4. Whenever you want to play such a game:

       sudo eac-setup boot

   It starts the kernel for games once. After the next restart, you are back in
   the normal one. The entry "CachyOS (EAC)" in the boot menu does the same.

5. In there, this tells you if everything is right:

       sudo eac-status

If something doesn't start anymore, turn Secure Boot off in the firmware settings.

If "pacman -Syu" complains about systemd-boot-cachyos-signed, then CachyOS hasn't
signed the newest version yet. Wait a day or two and try again.

Whether a game runs is still up to the game and to Epic. More about it:
https://wiki.cachyos.org/configuration/easy_anti_cheat/
END
    in_new chown "${users[0]}:${users[0]}" "$desktop/Easy Anti-Cheat.txt"
}

install_from_aur() {
    local name=$1 folder
    allow_sudo
    folder=$(as_user mktemp -d /var/tmp/aur.XXXXXX)
    as_user git clone --depth 1 "https://aur.archlinux.org/$name.git" "$folder/$name"
    as_user sh -c "cd '$folder/$name' && makepkg -si --noconfirm --needed"
    rm -rf "${new:?}$folder"
}

# Also when something went wrong.
clean_up() {
    local result=$?
    rm -f "$temporary_rule"
    rm -rf "$work"
    if [ $result != 0 ]; then
        printf '\n\e[1;31mThe installation stopped at: %s\e[0m\n' "$step"
        note "The lines above and $log say why."
        note "You can start this script again, it begins anew."
    fi
}

install_all() {
    local app name
    work=$(mktemp -d)
    trap clean_up EXIT
    exec > >(tee "$log") 2>&1

    prepare_disks
    detect_hardware
    install_system
    set_up_system
    create_users
    install_boot_menu
    copy_wifi

    title "Rusty Desktop"
    install_project rusty-desktop
    install_project rusty-lock
    turn_on_services
    for app in "${apps[@]}"; do optional "$app" install_project "$app"; done
    optional Allpack install_allpack
    in_new update-desktop-database -q /usr/local/share/applications || true

    if [ -n "$want_steam" ]; then optional Steam install_steam; fi
    if [ -n "$want_eac" ]; then optional "Kernel for EAC v2" install_eac; fi
    if [ -n "$want_aur" ]; then
        for name in yay-bin claude-desktop grayjay-bin; do
            optional "$name (from the AUR)" install_from_aur "$name"
        done
    fi
    install -m600 "$log" "$new/var/log/arch-install.log"
    sync
}

finish() {
    title "Done"
    if [ ${#problems[@]} -gt 0 ]; then
        warn "These didn't work. Everything else runs without them, you can install them later:"
        printf '     %s\n' "${problems[@]}"
        note "The reason is in /var/log/arch-install.log."
    fi
    note "Type reboot, and take the USB stick out when the screen turns black."
    if [ -e "$new/home/${users[0]}/Desktop/Easy Anti-Cheat.txt" ]; then
        note "For games with EAC v2, read \"Easy Anti-Cheat.txt\" on your desktop."
    fi
}

check_computer() {
    [ "$(id -u)" = 0 ] || stop "Please run this as root, from the Arch Linux USB stick."
    [ "$(uname -m)" = x86_64 ] || stop "This only works on 64-bit Intel and AMD computers."
    # Only the USB stick has this folder. Never run on an installed system.
    [ -d /run/archiso ] || stop "Please start the computer from the Arch Linux USB stick first."
    [ -d /sys/firmware/efi/efivars ] || stop "The USB stick was started in the old BIOS mode. \
Turn on UEFI in the firmware settings, and start it again."
    if ! curl -fsI --max-time 20 https://github.com >/dev/null; then
        stop "There is no internet. Plug in a cable, or connect to Wi-Fi with: iwctl"
    fi
    if mountpoint -q "$new"; then
        yes_no "Something is still mounted at $new, maybe from an earlier try. Unmount it?" y ||
            stop "Please unmount $new first."
        umount -R "$new"
        swapoff -a
    fi
}

main() {
    # With "curl ... | bash", the script itself would answer the questions.
    [ -t 0 ] || exec </dev/tty
    printf '\e[1mArch Linux with Rusty Desktop\e[0m\n'
    check_computer
    ask_keyboard
    choose_partitions
    ask_system
    ask_users
    ask_extras
    confirm
    install_all
    finish
}

main
