// SPDX-License-Identifier: GPL-3.0-only

//! Everything about the computer, like the program fastfetch shows it.

use std::{env, fs, path::Path};

use super::{output, users};
use crate::{config::Config, lang::t};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub computer: String,
    pub system: String,
    pub groups: Vec<Group>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub title: &'static str,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub name: String,
    pub value: String,
    /// How full it is, from 0.0 to 1.0.
    pub used: Option<f32>,
}

fn read(file: impl AsRef<Path>) -> String {
    let text = fs::read_to_string(file).unwrap_or_default();
    text.trim().to_string()
}

/// Finds "value" in lines like "name: value" or "name=value".
fn find<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix(name)?.trim_start();
        let value = rest.strip_prefix([':', '='])?;
        Some(value.trim().trim_matches('"'))
    })
}

fn gigabytes(bytes: f64) -> String {
    let size = bytes / 1024.0 / 1024.0 / 1024.0;
    match size {
        1000.0.. => format!("{:.1} TB", size / 1024.0),
        100.0.. => format!("{size:.0} GB"),
        _ => format!("{size:.1} GB"),
    }
}

fn used(used: f64, all: f64) -> (String, Option<f32>) {
    let part = used / all;
    let of = t("of", "z");
    let text = format!(
        "{} {of} {} ({:.0} %)",
        gigabytes(used),
        gigabytes(all),
        part * 100.0
    );
    (text, Some(part as f32))
}

fn duration(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    match (days, hours) {
        (0, 0) => format!("{minutes} min"),
        (0, _) => format!("{hours} h {minutes} min"),
        _ => format!("{days} {} {hours} h {minutes} min", t("d", "d")),
    }
}

/// This takes a moment, don't let a window wait for it.
pub fn read_all(config: &Config, screens: &[String]) -> About {
    let release = read("/etc/os-release");
    let system = find(&release, "PRETTY_NAME").unwrap_or("Linux").to_string();
    let computer = computer();
    let mut groups = vec![
        hardware(&computer, screens),
        storage(),
        software(&system),
        desktop(config),
        network(),
    ];
    for group in &mut groups {
        group.lines.retain(|line| !line.value.trim().is_empty());
    }
    groups.retain(|group| !group.lines.is_empty());
    About {
        computer,
        system,
        groups,
    }
}

fn line(name: &str, value: impl Into<String>) -> Line {
    Line {
        name: name.into(),
        value: value.into(),
        used: None,
    }
}

fn computer() -> String {
    let folder = Path::new("/sys/class/dmi/id");
    // Lenovo writes the name people know as the version.
    let useless = [
        "",
        "None",
        "Not Specified",
        "To be filled by O.E.M.",
        "Default string",
    ];
    let mut names = ["product_version", "product_family", "product_name"]
        .map(|file| read(folder.join(file)))
        .into_iter()
        .filter(|name| !useless.contains(&name.as_str()) && !name.starts_with(char::is_numeric));
    let vendor = read(folder.join("sys_vendor"));
    let vendor = match vendor.as_str() {
        "LENOVO" => "Lenovo",
        vendor => vendor,
    };
    match names.next() {
        Some(name) if name.starts_with(vendor) => name,
        Some(name) => format!("{vendor} {name}").trim().into(),
        None => vendor.into(),
    }
}

fn hardware(computer: &str, screens: &[String]) -> Group {
    let mut lines = vec![
        line(t("Computer", "Počítač"), computer),
        line(t("Processor", "Procesor"), processor()),
    ];
    for name in graphics() {
        lines.push(line(t("Graphics", "Grafika"), name));
    }
    for screen in screens {
        lines.push(line(t("Display", "Obrazovka"), screen));
    }
    let bios = Path::new("/sys/class/dmi/id");
    let version = read(bios.join("bios_version"));
    let date = read(bios.join("bios_date"));
    lines.push(line(
        "BIOS",
        format!("{}, {date}", version.replace(" )", ")")),
    ));
    lines.push(line(
        t("Temperature", "Teplota"),
        temperature().unwrap_or_default(),
    ));
    Group {
        title: t("Hardware", "Hardware"),
        lines,
    }
}

fn processor() -> String {
    let info = read("/proc/cpuinfo");
    let name = find(&info, "model name").unwrap_or_default();
    let name = name.replace("(R)", "").replace("(TM)", "");
    let name = name
        .split(" @")
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    let threads = info
        .lines()
        .filter(|line| line.starts_with("processor"))
        .count();
    let cores: usize = find(&info, "cpu cores")
        .and_then(|cores| cores.parse().ok())
        .unwrap_or(0);
    let mut text = name;
    if cores > 0 {
        let (core, thread) = (t("cores", "jader"), t("threads", "vláken"));
        text += &format!(", {cores} {core}, {threads} {thread}");
    }
    let fastest = read("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq");
    if let Ok(fastest) = fastest.parse::<f32>() {
        text += &format!(", {:.1} GHz", fastest / 1e6);
    }
    text
}

fn graphics() -> Vec<String> {
    let cards = fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten();
    let mut cards: Vec<_> = cards
        // "card1", not "card1-HDMI-A-1".
        .filter(|card| {
            let name = card.file_name().to_string_lossy().into_owned();
            (name.strip_prefix("card")).is_some_and(|rest| rest.parse::<u32>().is_ok())
        })
        .map(|card| card.path().join("device"))
        .collect();
    cards.sort();
    let names = fs::read("/usr/share/hwdata/pci.ids").unwrap_or_default();
    let names = String::from_utf8_lossy(&names);
    cards
        .iter()
        .filter_map(|card| {
            let id = |file: &str| read(card.join(file)).trim_start_matches("0x").to_string();
            let (vendor, device) = (id("vendor"), id("device"));
            (!vendor.is_empty()).then(|| {
                card_name(&names, &vendor, &device).unwrap_or(format!("{vendor}:{device}"))
            })
        })
        .collect()
}

/// In the list, devices are indented below their vendor.
fn card_name(names: &str, vendor: &str, device: &str) -> Option<String> {
    let mut lines = names.lines().skip_while(|line| !line.starts_with(vendor));
    let vendor = lines.next()?.get(4..)?.trim();
    let device = lines
        .take_while(|line| line.starts_with(['\t', '#']))
        .find_map(|line| line.strip_prefix('\t')?.strip_prefix(device))?
        .trim();
    // The name people know is in brackets: "GP108M [GeForce MX150]".
    let short = |name: &str| match (name.rfind('['), name.rfind(']')) {
        (Some(start), Some(end)) if start < end => name[start + 1..end].to_string(),
        _ => name.to_string(),
    };
    let vendor = short(vendor).replace(" Corporation", "");
    Some(format!("{vendor} {}", short(device)))
}

fn temperature() -> Option<String> {
    let zones = fs::read_dir("/sys/class/thermal").ok()?.flatten();
    let zone = zones
        .map(|zone| zone.path())
        .find(|zone| read(zone.join("type")) == "x86_pkg_temp")?;
    let degrees = read(zone.join("temp")).parse::<f32>().ok()? / 1000.0;
    Some(format!("{degrees:.0} °C"))
}

fn storage() -> Group {
    let memory = read("/proc/meminfo");
    let bytes = |name: &str| {
        let value = find(&memory, name)?.split_whitespace().next()?;
        Some(value.parse::<f64>().ok()? * 1024.0)
    };
    let mut lines = Vec::new();
    let mut add = |name: String, (value, used): (String, Option<f32>)| {
        lines.push(Line { name, value, used });
    };
    if let (Some(all), Some(free)) = (bytes("MemTotal"), bytes("MemAvailable")) {
        add(t("Memory", "Paměť").into(), used(all - free, all));
    }
    if let (Some(all), Some(free)) = (bytes("SwapTotal"), bytes("SwapFree"))
        && all > 0.0
    {
        add(t("Swap", "Odkládací paměť").into(), used(all - free, all));
    }
    for (folder, kind) in disks(&read("/proc/mounts")) {
        let Ok(disk) = rustix::fs::statvfs(&folder) else {
            continue;
        };
        let all = disk.f_blocks as f64 * disk.f_frsize as f64;
        if all <= 0.0 {
            continue;
        }
        let free = disk.f_bfree as f64 * disk.f_frsize as f64;
        let (value, part) = used(all - free, all);
        let name = format!("{} {folder}", t("Disk", "Disk"));
        add(name, (format!("{value}  {kind}"), part));
    }
    Group {
        title: t("Memory and disks", "Paměť a disky"),
        lines,
    }
}

/// The folders where real disks are, with the kind of file system. Each disk
/// only once: btrfs often has several folders of the same one.
fn disks(mounts: &str) -> Vec<(String, String)> {
    let mut devices = Vec::new();
    let mut disks = Vec::new();
    for line in mounts.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [device, folder, kind, ..] = fields[..] else {
            continue;
        };
        // Loops are files that look like disks, such as Snap packages.
        let real = device.starts_with("/dev/") && !device.starts_with("/dev/loop");
        if real && !devices.contains(&device) {
            devices.push(device);
            disks.push((folder.replace("\\040", " "), kind.to_string()));
        }
    }
    disks
}

fn software(system: &str) -> Group {
    let uptime = read("/proc/uptime");
    let uptime = uptime
        .split('.')
        .next()
        .and_then(|seconds| seconds.parse().ok());
    let shell = env::var("SHELL").unwrap_or_default();
    let version = output(&shell, &["--version"]).unwrap_or_default();
    let version = version
        .split_whitespace()
        .find(|word| word.starts_with(|char: char| char.is_ascii_digit()))
        .map(|word| word.split('(').next().unwrap_or(word).to_string())
        .unwrap_or_default();
    let shell = shell.rsplit('/').next().unwrap_or_default();
    let started = output("systemctl", &["--version"]).unwrap_or_default();
    let started: Vec<&str> = started.split_whitespace().take(2).collect();
    let language = env::var("LANG").unwrap_or_default();
    Group {
        title: t("System", "Systém"),
        lines: vec![
            line(
                t("System", "Systém"),
                format!("{system} {}", env::consts::ARCH),
            ),
            line(t("Kernel", "Jádro"), read("/proc/sys/kernel/osrelease")),
            line(
                t("Running for", "Běží už"),
                uptime.map(duration).unwrap_or_default(),
            ),
            line(t("Packages", "Balíčky"), packages()),
            line(t("Shell", "Shell"), format!("{shell} {version}")),
            line(t("Started by", "Spouští"), started.join(" ")),
            line(t("Language", "Jazyk"), language),
        ],
    }
}

fn packages() -> String {
    let folders = |folder: &str| {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        entries.filter(|entry| entry.path().is_dir()).count()
    };
    let debian = read("/var/lib/dpkg/status");
    let debian = debian
        .lines()
        .filter(|line| *line == "Status: install ok installed")
        .count();
    let home = env::home_dir()
        .unwrap_or_default()
        .join(".local/share/flatpak/app");
    let counts = [
        (folders("/var/lib/pacman/local"), "pacman"),
        (debian, "dpkg"),
        (
            folders("/var/lib/flatpak/app") + folders(&home.to_string_lossy()),
            "flatpak",
        ),
    ];
    let counts: Vec<String> = (counts.iter())
        .filter(|(count, _)| *count > 0)
        .map(|(count, name)| format!("{count} ({name})"))
        .collect();
    counts.join(", ")
}

fn desktop(config: &Config) -> Group {
    let look = &config.look;
    let mode = match look.dark {
        true => t("Dark", "Tmavý"),
        false => t("Light", "Světlý"),
    };
    let screen = match env::var("WAYLAND_DISPLAY") {
        Ok(name) => format!("Wayland ({name})"),
        Err(_) => "Wayland".into(),
    };
    let pointer = env::var("XCURSOR_THEME").unwrap_or(t("Default", "Výchozí").into());
    Group {
        title: t("Desktop", "Prostředí"),
        lines: vec![
            line(t("Version", "Verze"), env!("CARGO_PKG_VERSION")),
            line(
                t("Window manager", "Správce oken"),
                "cosmic-comp (System76, GPL-3.0)",
            ),
            line(t("Graphics system", "Grafický systém"), screen),
            line(t("Theme", "Vzhled"), format!("{mode}, {}", look.accent)),
            line(t("App icons", "Ikony aplikací"), look.icon_theme.as_str()),
            line(t("Font", "Písmo"), look.font.as_str()),
            line(
                t("Pointer", "Ukazatel"),
                format!("{pointer}, {} px", config.mouse.pointer_size),
            ),
            line(
                t("Settings file", "Soubor nastavení"),
                crate::config::file().display().to_string(),
            ),
        ],
    }
}

fn network() -> Group {
    let users = users::users();
    let me = users.iter().find(|user| user.me);
    let me = me.map(|user| match user.full_name.is_empty() {
        true => user.name.clone(),
        false => format!("{} ({})", user.full_name, user.name),
    });
    let addresses = output("ip", &["-o", "-4", "addr", "show", "scope", "global"]);
    let mut lines = vec![
        line(t("Name", "Název"), read("/proc/sys/kernel/hostname")),
        line(t("User", "Uživatel"), me.unwrap_or_default()),
    ];
    for (name, address) in addresses_of(&addresses.unwrap_or_default()) {
        lines.push(line(
            &format!("{} ({name})", t("IP address", "IP adresa")),
            address,
        ));
    }
    Group {
        title: t("Name and network", "Název a síť"),
        lines,
    }
}

/// Lines like "2: wlan0    inet 192.168.1.5/24 brd …".
fn addresses_of(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace().skip(1);
            let name = words.next()?;
            let address = words.skip_while(|word| *word != "inet").nth(1)?;
            Some((name.into(), address.split('/').next()?.into()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading() {
        assert_eq!(find("NAME=\"a b\"\nID=c", "ID"), Some("c"));
        assert_eq!(find("model name\t: Intel", "model name"), Some("Intel"));
        assert_eq!(find("MemTotalX: 1", "MemTotal"), None);
        assert_eq!(duration(59), "0 min");
        assert_eq!(duration(2 * 86400 + 3 * 3600 + 240), "2 d 3 h 4 min");
        assert_eq!(gigabytes(16.0 * 1024f64.powi(3)), "16.0 GB");
    }

    #[test]
    fn graphics_cards() {
        let names = "# list\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t5917  Wrong\n\
                     8086  Intel Corporation\n\t5916  HD Graphics 620\n\t\t1028 0001  Dell\n\
                     \t5917  UHD Graphics 620\n10de  NVIDIA Corporation\n\
                     \t1d10  GP108M [GeForce MX150]\n";
        let name = |vendor, device| card_name(names, vendor, device);
        assert_eq!(name("8086", "5917").unwrap(), "Intel UHD Graphics 620");
        assert_eq!(name("10de", "1d10").unwrap(), "NVIDIA GeForce MX150");
        assert_eq!(name("8086", "1d10"), None);
    }

    #[test]
    fn disks_are_listed_once() {
        let mounts = "proc /proc proc rw 0 0\n/dev/sda2 / btrfs rw 0 0\n\
                      /dev/sda2 /home btrfs rw 0 0\n/dev/loop0 /snap/x squashfs ro 0 0\n\
                      /dev/sda1 /my\\040boot vfat rw 0 0\n";
        let folders: Vec<_> = disks(mounts)
            .into_iter()
            .map(|(folder, _)| folder)
            .collect();
        assert_eq!(folders, ["/", "/my boot"]);
    }
}
