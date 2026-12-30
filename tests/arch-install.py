#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Tries arch.sh in a virtual computer: installs everything from the official Arch
Linux USB image, answers the questions like a person would, starts the new system,
logs in, and sets up the kernel for Easy Anti-Cheat with Secure Boot and a TPM.

    tests/arch-install.py archlinux.iso FOLDER

FOLDER gets the pictures and everything that was on the screen. It needs
qemu, ovmf, swtpm, python-pexpect and python-pillow. GitHub runs it for every
change of arch.sh.
"""
import functools
import http.server
import pathlib
import re
import shutil
import socket
import subprocess
import sys
import threading
import time

import pexpect
from PIL import Image

HERE = pathlib.Path(__file__).resolve().parent
OVMF = pathlib.Path("/usr/share/OVMF")
USER, PASSWORD = "honza", "heslotest"
# Everything that could go wrong on the way to the new system.
SECOND, STRANGE = "guest1", ' a:b\\c$"1\' '
# Colours, and notes of systemd for the terminal.
HIDDEN = r"\x1b\].*?(\x1b\\|\x07)|\x1b\[[0-9;?]*[a-zA-Z]"
PROMPT = "READY-FOR-MORE> "
# The new system speaks Czech.
SUDO = r"\[sudo\][^\n]*: ?"
MINUTE = 60

iso = pathlib.Path(sys.argv[1]).resolve()
out = pathlib.Path(sys.argv[2]).resolve()
problems = []


def say(text):
    print(f"\n#### {text}", flush=True)


def check(name, good, details=""):
    print(f"{'  ok ' if good else ' BAD '} {name} {'' if good else details}", flush=True)
    if not good:
        problems.append(name)


class Computer:
    """A virtual computer with UEFI, a TPM and an NVMe disk."""

    def __init__(self, extra=()):
        self.control = out / "control"
        self.control.unlink(missing_ok=True)
        tpm = out / "tpm"
        tpm.mkdir(exist_ok=True)
        self.tpm = subprocess.Popen(["swtpm", "socket", "--tpm2", "--tpmstate", f"dir={tpm}",
                                     "--ctrl", f"type=unixio,path={tpm}/socket"])
        time.sleep(1)
        self.serial = pexpect.spawn("qemu-system-x86_64", [
            "-machine", "q35,smm=on,accel=kvm,kernel-irqchip=split", "-cpu", "host",
            "-smp", "4", "-m", "8G", "-display", "none", "-serial", "stdio",
            "-monitor", f"unix:{self.control},server,nowait",
            "-global", "driver=cfi.pflash01,property=secure,value=on",
            "-global", "ICH9-LPC.disable_s3=1",
            "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={OVMF}/OVMF_CODE_4M.secboot.fd",
            "-drive", f"if=pflash,format=raw,unit=1,file={out}/firmware.fd",
            "-device", "intel-iommu",
            "-chardev", f"socket,id=tpm,path={tpm}/socket", "-tpmdev", "emulator,id=tpm0,chardev=tpm",
            "-device", "tpm-crb,tpmdev=tpm0",
            "-drive", f"if=none,id=disk,format=raw,file={out}/disk.img,cache=unsafe,discard=unmap",
            "-device", "nvme,drive=disk,serial=test", "-device", "virtio-vga",
            "-device", "qemu-xhci", "-device", "usb-kbd", "-device", "usb-tablet",
            "-nic", "user,model=virtio-net-pci", *extra,
        ], encoding="utf-8", codec_errors="replace", timeout=2 * MINUTE)
        self.serial.logfile_read = open(out / "screen.txt", "a")

    def ask_qemu(self, command):
        with socket.socket(socket.AF_UNIX) as line:
            line.connect(str(self.control))
            line.settimeout(20)
            line.recv(4096)
            line.sendall(command.encode() + b"\n")
            time.sleep(0.4)
            line.recv(65536)

    def keys(self, *names):
        for name in names:
            self.ask_qemu(f"sendkey {name}")

    def picture(self, name):
        raw = out / "picture.ppm"
        self.ask_qemu(f"screendump {raw}")
        time.sleep(1)
        Image.open(raw).save(out / f"{name}.png")
        raw.unlink()

    def shell(self):
        self.serial.sendline(f"stty cols 250; PS1='{PROMPT[:5]}''{PROMPT[5:]}'; bind 'set enable-bracketed-paste off'")
        self.serial.expect_exact(PROMPT)
        self.run("true")

    def run(self, command, wait=2 * MINUTE):
        """What the command says. The password for sudo gets typed."""
        self.serial.sendline(command)
        self.serial.expect_exact("\n")
        said = ""
        while True:
            which = self.serial.expect([PROMPT, SUDO], timeout=wait)
            said += self.serial.before
            if which == 0:
                return re.sub(HIDDEN, "", said).replace("\r", "").strip()
            self.serial.sendline(PASSWORD)

    def log_in(self, name, password):
        self.serial.expect(r"(archiso|test-pc) login: ", timeout=4 * MINUTE)
        time.sleep(1)
        self.serial.sendline(name)
        if password is not None:
            self.serial.expect("(Password|Heslo): ")
            self.serial.sendline(password)
        self.serial.expect(r"[$#%] ")
        self.serial.sendline("exec bash --norc")
        self.serial.expect(r"[$#] ")
        self.shell()

    def turn_off(self):
        self.serial.sendline("sudo systemctl poweroff || systemctl poweroff")
        if self.serial.expect([pexpect.EOF, SUDO], timeout=3 * MINUTE):
            self.serial.sendline(PASSWORD)
            self.serial.expect_exact(pexpect.EOF, timeout=3 * MINUTE)
        self.serial.close()
        self.tpm.wait(20)


def prepare():
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy(OVMF / "OVMF_VARS_4M.fd", out / "firmware.fd")
    subprocess.run(["truncate", "-s", "60G", out / "disk.img"], check=True)
    subprocess.run(["bsdtar", "-xf", iso, "-C", out, "--strip-components=3",
                    "arch/boot/x86_64/vmlinuz-linux", "arch/boot/x86_64/initramfs-linux.img"], check=True)
    # Only arch.sh is served to the virtual computer.
    served = out / "served"
    served.mkdir(exist_ok=True)
    shutil.copy(HERE.parent / "arch.sh", served)
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=served)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 8000), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()


def answer_questions(serial):
    def answer(question, text):
        serial.expect_exact(question)
        serial.sendline(text)

    serial.expect_exact("swap   /dev/nvme0n1p2")
    answer("Keyboard layouts", "cz;us")
    answer("Keyboard layouts", "cz,us")
    answer("This looks like a desktop. Is that right?", "")
    answer("Name of the computer", "test-pc")
    answer("Language:", "2")
    answer("Time zone", "Europe/Nowhere")
    answer("Time zone", "")
    answer("Name to log in with", "Honza")
    answer("Name to log in with", "root")
    answer("Name to log in with", USER)
    answer("Full name", "Jan Žluťoučký")
    answer(f"Password for {USER}", PASSWORD)
    answer("The same again", "wrong")
    answer(f"Password for {USER}", PASSWORD)
    answer("The same again", PASSWORD)
    answer("Add another user?", "y")
    answer("Name to log in with", SECOND)
    answer("Full name", "")
    answer(f"Password for {SECOND}", STRANGE)
    answer("The same again", STRANGE)
    answer("an administrator, too?", "")
    answer("Add another user?", "")
    answer("Set a password for root anyway?", "")
    answer("Install the kernel for EAC v2?", "")
    answer("Install Steam?", "")
    answer("Install yay", "")
    answer("Install Claude and Grayjay", "")
    answer("Type yes", "yes")


def install():
    say("Starting the Arch Linux USB stick")
    name = subprocess.run(["blkid", "-s", "UUID", "-o", "value", iso], check=True, text=True,
                          capture_output=True).stdout.strip()
    pc = Computer(["-cdrom", str(iso), "-kernel", str(out / "vmlinuz-linux"),
                   "-initrd", str(out / "initramfs-linux.img"), "-append",
                   f"archisobasedir=arch archisosearchuuid={name} console=ttyS0,115200"])
    pc.log_in("root", None)
    pc.run(r"printf 'size=1G,type=U\nsize=2G,type=S\nsize=45G\nsize=1G\n' | sfdisk -X gpt /dev/nvme0n1")
    pc.run("udevadm settle; mkfs.fat -F 32 /dev/nvme0n1p1; mkfs.ext4 -qL 'My files' /dev/nvme0n1p4")
    pc.run("mount /dev/nvme0n1p1 /mnt; mkdir -p /mnt/EFI/Microsoft/Boot; echo win >/mnt/EFI/Microsoft/Boot/x; "
           "echo old >/mnt/intel-ucode.img; umount /mnt")
    pc.run("mount /dev/nvme0n1p4 /mnt; echo precious >/mnt/file; umount /mnt")
    pc.run("until curl -fsI https://github.com >/dev/null; do sleep 1; done; curl -O http://10.0.2.2:8000/arch.sh")

    say("Installing")
    for step, complaint in [
        ("true", "Nothing is mounted at /mnt"),
        ("mkfs.ext4 -qF /dev/nvme0n1p3; mount /dev/nvme0n1p3 /mnt", "The boot partition is missing"),
        ("mount --mkdir /dev/nvme0n1p4 /mnt/boot", "has to be formatted with FAT32"),
    ]:
        said = pc.run(f"{step}; bash arch.sh /mnt")
        check(complaint, complaint in said, said)
    pc.run("umount /mnt/boot; mount /dev/nvme0n1p1 /mnt/boot; mkswap /dev/nvme0n1p2; swapon /dev/nvme0n1p2")
    pc.serial.sendline("bash arch.sh /mnt")
    answer_questions(pc.serial)
    start = time.monotonic()
    which = pc.serial.expect([r"== Done", r"The installation stopped at[^\r]*"], timeout=50 * MINUTE)
    pc.serial.expect_exact(PROMPT)
    said = pc.serial.before
    print(f"It took {(time.monotonic() - start) / 60:.0f} minutes.\n{said}")
    check("installed", which == 0, said)
    if which:
        sys.exit(1)
    check("every optional part worked", "These didn't work" not in said, said)
    said = pc.run("bash arch.sh /mnt")
    check("doesn't install twice", "There is already a system" in said, said)
    # Only so that this test can also look inside.
    pc.run("sed -i 's/ rw$/ rw console=tty0 console=ttyS0,115200/' /mnt/boot/loader/entries/arch.conf")
    pc.turn_off()


def look_inside(pc):
    say("Looking at the new system")
    pc.run("sudo true")  # the first time, it explains itself
    failed = pc.run("systemctl --failed --no-legend --plain")
    check("no service failed", not failed, failed)
    for name, command, expected in [
        ("the firmware knows the boot menu",
         "efibootmgr | grep \"^Boot$(efibootmgr | sed -n 's/BootCurrent: //p')\" | cut -c11-28", "Linux Boot Manager"),
        ("root", "findmnt -no FSTYPE /", "ext4"),
        ("boot", "findmnt -no FSTYPE /boot", "vfat"),
        ("swap", "swapon --show=NAME --noheadings", "/dev/nvme0n1p2"),
        ("name", "cat /etc/hostname", "test-pc"),
        ("language", "locale 2>&1 | grep ^LANG=", "LANG=cs_CZ.UTF-8"),
        ("time zone", "readlink /etc/localtime", "/usr/share/zoneinfo/Europe/Prague"),
        ("administrator", "id -nG", f"{USER} wheel"),
        ("second user", f"id -nG {SECOND}", SECOND),
        ("full name", f"getent passwd {USER} | cut -d: -f5", "Jan Žluťoučký"),
        ("root is locked", "sudo passwd -S root | cut -d' ' -f2", "L"),
        ("temporary sudo rule is gone", "sudo ls /etc/sudoers.d", "10-wheel"),
        ("Windows is still there", "sudo cat /boot/EFI/Microsoft/Boot/x", "win"),
        ("other partition", "sudo mount /dev/nvme0n1p4 /mnt; cat /mnt/file; sudo umount /mnt", "precious"),
        ("boot is private", "stat -c %a /boot", "700"),
        ("it is a desktop", "grep num_lock ~/.config/desktop/settings.toml", "num_lock = true"),
        ("guide", "stat -c '%U %a' ~/Desktop/Easy*", f"{USER} 644"),
        ("log is private", "stat -c '%U %a' /var/log/arch-install.log", "root 600"),
        ("no passwords in the log", f"sudo grep -c {PASSWORD} /var/log/arch-install.log", "0"),
        ("libraries", "ldd /usr/local/bin/* /usr/local/lib/rusty-*/* 2>/dev/null | grep -c 'not found'", "0"),
        ("the rest is from Arch", "LC_ALL=C pacman -Qi | awk '/^Name/ {n = $3} /^Packager/ && !/@archlinux.org/ {print n}' "
         "| grep -v debug | xargs",
         "cachyos-eac-signing-key cachyos-keyring claude-desktop grayjay-bin linux-cachyos-eac yay-bin"),
        ("nothing left over", "ls /var/tmp /var/cache | grep -cE 'aur|eac'", "0"),
        # There is no such card in here, but at least the packages have to fit together.
        ("driver for NVIDIA", "pacman -Sp nvidia-open nvidia-utils linux-cachyos-eac-nvidia-open >/dev/null; echo $?", "0"),
        ("driver for older NVIDIA cards",
         "pacman -Sp linux-headers nvidia-580xx-dkms nvidia-580xx-utils linux-cachyos-eac-nvidia-580xx >/dev/null; "
         "echo $?", "0"),
        ("AUR", "pacman -Qmq | grep -v debug | xargs", None),
    ]:
        said = pc.run(command)
        if expected is None:
            print(f"      {name}: {said}")
        else:
            check(name, said == expected, f"is {said!r} and not {expected!r}")
    for unit in "rusty-login NetworkManager bluetooth fstrim.timer systemd-boot-update".split():
        check(unit, pc.run(f"systemctl is-enabled {unit}") == "enabled")
    for program in ("rex rexplorer rzip rcode allpack rusty-lock rusty-desktop yay steam claude-desktop "
                    "firefox grayjay eac-setup eac-status").split():
        check(program, pc.run(f"command -v {program} >/dev/null; echo $?") == "0")
    print(pc.run("cat ~/.config/desktop/settings.toml /etc/vconsole.conf; df -h / /boot; free -m; sudo bootctl list"))


def look_at_desktop(pc):
    say("Logging in on the screen")
    time.sleep(20)
    pc.picture("2-login")
    pc.keys(*PASSWORD, "ret")
    time.sleep(25)
    pc.picture("3-desktop")
    pc.keys("meta_l")
    time.sleep(4)
    pc.picture("4-start-menu")
    pc.keys("esc")
    said = pc.run(f"pgrep -u {USER} -l 'cosmic-comp|taskbar' | cut -d' ' -f2 | sort -u | xargs")
    check("the desktop runs", said == "cosmic-comp taskbar", said)
    print(pc.run("journalctl -b -p warning --no-pager | tail -40"))


def set_up_eac(pc):
    say("Setting up the kernel for EAC")
    pc.serial.sendline("sudo eac-setup; echo result $?")
    answers = {r"\[y/N\] ": "y", r"\[[AY]/n\]": "", SUDO: PASSWORD, r"result (\d+)": None}
    while True:
        answer = list(answers.values())[pc.serial.expect(list(answers), timeout=15 * MINUTE)]
        if answer is None:
            break
        pc.serial.sendline(answer)
    check("eac-setup", pc.serial.match.group(1) == "0")
    pc.serial.expect_exact(PROMPT)
    pc.turn_off()

    pc = Computer()
    pc.log_in(USER, PASSWORD)
    said = pc.run("bootctl status 2>/dev/null | grep -i 'secure boot'")
    check("the normal kernel starts with Secure Boot", "enabled" in said, said)
    # It restarts the computer at the end.
    pc.serial.sendline("sudo eac-setup boot")
    pc.serial.expect(SUDO)
    pc.serial.sendline(PASSWORD)
    pc.log_in(USER, PASSWORD)
    said = pc.run("uname -r")
    check("the kernel for EAC runs", "eac" in said, said)
    said = pc.run("sudo eac-status")
    print(said)
    check("eac-status", "[FAIL]" not in said and "[ OK ]" in said, said)
    time.sleep(15)
    pc.picture("5-login-in-eac-kernel")
    pc.turn_off()


def main():
    prepare()
    install()
    pc = Computer()
    time.sleep(6)
    pc.picture("1-start")
    pc.log_in(SECOND, STRANGE)
    check("strange password", pc.run("whoami") == SECOND)
    pc.serial.sendline("exit")
    pc.log_in(USER, PASSWORD)
    look_inside(pc)
    look_at_desktop(pc)
    set_up_eac(pc)
    say("Everything works." if not problems else "Not right: " + ", ".join(problems))
    sys.exit(1 if problems else 0)


main()
