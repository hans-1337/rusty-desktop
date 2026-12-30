// SPDX-License-Identifier: GPL-3.0-only

//! Disks and USB sticks, with udisks. Only drives that can be unplugged can be
//! erased here, never the ones that the system runs from.

use std::{
    collections::HashMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, Value},
};

use super::{output, run};
use crate::{lang::t, modules::installed};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    /// Like "/dev/sda".
    pub path: String,
    pub model: String,
    pub size: u64,
    /// Tells two drives of the same kind apart, if they have a number.
    pub serial: String,
    /// It can be unplugged, and nothing of the system is on it.
    pub removable: bool,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub path: String,
    pub label: String,
    /// A new one each time it is erased.
    pub id: String,
    pub size: u64,
    /// Like "ext4", or empty.
    pub format: String,
    /// In bytes: used, all. Only while it is mounted.
    pub used: Option<(u64, u64)>,
    /// The folder where its files are, or empty.
    pub folder: String,
}

#[derive(Deserialize)]
struct List {
    blockdevices: Vec<Device>,
}

#[derive(Deserialize)]
struct Device {
    path: String,
    label: Option<String>,
    model: Option<String>,
    size: Option<u64>,
    fstype: Option<String>,
    fsused: Option<u64>,
    fssize: Option<u64>,
    #[serde(default)]
    mountpoints: Vec<Option<String>>,
    #[serde(default)]
    rm: bool,
    /// How it is connected, like "usb".
    tran: Option<String>,
    serial: Option<String>,
    uuid: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    children: Vec<Device>,
}

pub fn read() -> Vec<Disk> {
    let columns = "PATH,LABEL,MODEL,SIZE,FSTYPE,FSUSED,FSSIZE,MOUNTPOINTS,RM,TRAN,SERIAL,UUID,TYPE";
    let list = output("lsblk", &["--json", "--bytes", "--tree", "-o", columns]);
    match parse(&list.unwrap_or_default()) {
        Ok(disks) => disks,
        Err(err) => {
            eprintln!("Couldn't read the list of disks: {err}");
            Vec::new()
        }
    }
}

fn parse(list: &str) -> serde_json::Result<Vec<Disk>> {
    let list: List = serde_json::from_str(list)?;
    let disks = list.blockdevices.into_iter();
    Ok(disks
        // Card readers without a card have no size.
        .filter(|disk| disk.kind == "disk" && disk.size.unwrap_or(0) > 0)
        .filter(|disk| !disk.path.starts_with("/dev/zram"))
        .map(|disk| Disk {
            path: disk.path.clone(),
            model: disk.model.clone().unwrap_or_default().trim().into(),
            size: disk.size.unwrap_or(0),
            serial: disk.serial.clone().unwrap_or_default(),
            removable: can_be_unplugged(&disk) && !is_needed(&disk),
            parts: parts(&disk),
        })
        .collect())
}

/// Disks inside of the computer can be plugged in while it runs too, but they
/// don't count.
fn can_be_unplugged(disk: &Device) -> bool {
    // Some are soldered in, and look the same otherwise.
    let is_card = || {
        let name = disk.path.trim_start_matches("/dev/");
        let kind = fs::read_to_string(format!("/sys/block/{name}/device/type"));
        kind.is_ok_and(|kind| kind.trim() == "SD")
    };
    disk.rm || disk.tran.as_deref() == Some("usb") || is_card()
}

/// The system uses something on it.
fn is_needed(device: &Device) -> bool {
    let own_places = ["/run/media/", "/media/"];
    let needed = |folder: &String| !own_places.iter().any(|place| folder.starts_with(place));
    device.mountpoints.iter().flatten().any(needed) || device.children.iter().any(is_needed)
}

/// Everything with files on it, also inside of encrypted parts.
fn parts(device: &Device) -> Vec<Part> {
    let mut found = Vec::new();
    if device.fstype.is_some() || device.kind == "part" && device.children.is_empty() {
        let folder = device.mountpoints.iter().flatten().next();
        found.push(Part {
            path: device.path.clone(),
            label: device.label.clone().unwrap_or_default(),
            id: device.uuid.clone().unwrap_or_default(),
            size: device.size.unwrap_or(0),
            format: device.fstype.clone().unwrap_or_default(),
            used: device.fsused.zip(device.fssize),
            folder: folder.cloned().unwrap_or_default(),
        });
    }
    found.extend(device.children.iter().flat_map(parts));
    found
}

impl Disk {
    /// Another drive can be at the same place a moment later, even one of the
    /// same kind. What is on it, and its number, tell them apart.
    pub fn is_same(&self, other: &Disk) -> bool {
        let what = |disk: &Disk| {
            let parts = disk.parts.iter();
            let parts: Vec<_> = parts.map(|part| (part.id.clone(), part.size)).collect();
            (
                disk.path.clone(),
                disk.model.clone(),
                disk.size,
                disk.serial.clone(),
                parts,
            )
        };
        what(self) == what(other)
    }
}

impl Part {
    pub fn name(&self) -> String {
        match (self.folder.as_str(), self.label.as_str()) {
            ("/", _) => t("System", "Systém").into(),
            ("/home", _) => t("Your files", "Vaše soubory").into(),
            ("/boot" | "/boot/efi" | "/efi", _) => {
                t("Start of the computer", "Start počítače").into()
            }
            ("[SWAP]", _) => t("Swap memory", "Odkládací paměť").into(),
            (_, "") => self.path.trim_start_matches("/dev/").into(),
            (_, label) => label.into(),
        }
    }

    pub fn can_open(&self) -> bool {
        let others = [
            "",
            "swap",
            "crypto_LUKS",
            "LVM2_member",
            "linux_raid_member",
        ];
        !others.contains(&self.format.as_str())
    }
}

pub fn mount(part: &str) -> Result<(), String> {
    run("udisksctl", &["mount", "--block-device", part])
}

/// Everything is written first, then it can be unplugged.
pub fn eject(disk: &Disk) -> Result<(), String> {
    unmount(disk)?;
    run("udisksctl", &["power-off", "--block-device", &disk.path]).or_else(|err| {
        // Card readers can't be turned off, but nothing is in use any more.
        eprintln!("{} stays on: {err}", disk.path);
        Ok(())
    })
}

fn unmount(disk: &Disk) -> Result<(), String> {
    for part in disk.parts.iter().filter(|part| !part.folder.is_empty()) {
        run("udisksctl", &["unmount", "--block-device", &part.path]).map_err(|_| {
            t(
                "Something still uses it. Close its files and try again.",
                "Něco ho ještě používá. Zavřete jeho soubory a zkuste to znovu.",
            )
        })?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Exfat,
    Fat32,
    Ext4,
}

impl Format {
    /// The ones that this computer can make.
    pub fn possible() -> Vec<Format> {
        let all = [Format::Exfat, Format::Fat32, Format::Ext4];
        let can = |format: &Format| {
            let program = format.program();
            installed(program) || installed(&format!("/usr/sbin/{program}"))
        };
        all.into_iter().filter(can).collect()
    }

    fn program(self) -> &'static str {
        match self {
            Format::Exfat => "mkfs.exfat",
            Format::Fat32 => "mkfs.fat",
            Format::Ext4 => "mkfs.ext4",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Exfat => "exFAT",
            Format::Fat32 => "FAT32",
            Format::Ext4 => "ext4",
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            Format::Exfat => t(
                "Works with nearly every computer and phone",
                "Funguje skoro s každým počítačem a telefonem",
            ),
            Format::Fat32 => t(
                "For old devices, files up to 4 GB",
                "Pro stará zařízení, soubory do 4 GB",
            ),
            Format::Ext4 => t("Only for Linux", "Jen pro Linux"),
        }
    }

    /// How udisks calls it.
    fn id(self) -> &'static str {
        match self {
            Format::Exfat => "exfat",
            Format::Fat32 => "vfat",
            Format::Ext4 => "ext4",
        }
    }

    /// The longest name that fits.
    fn longest(self) -> usize {
        if self == Format::Ext4 { 16 } else { 11 }
    }
}

pub fn clean_label(label: &str, format: Format) -> String {
    let fine = |char: &char| char.is_ascii_alphanumeric() || " -_".contains(*char);
    let label: String = label.chars().filter(fine).take(format.longest()).collect();
    match format {
        Format::Fat32 => label.trim().to_uppercase(),
        _ => label.trim().into(),
    }
}

/// Erases everything on the disk and makes one new, empty part.
pub fn format(disk: &Disk, format: Format, label: &str) -> Result<(), String> {
    // It may have been unplugged since then, and another one be there now.
    let mut now = read().into_iter();
    let same = now.find(|now| now.removable && now.is_same(disk));
    let Some(disk) = same else {
        let text = t(
            "This drive isn't there any more, so nothing was erased.",
            "Tento disk už není připojený, takže se nic nesmazalo.",
        );
        return Err(text.into());
    };
    unmount(&disk)?;
    erase(&disk.path, format, label).map_err(|err| err.to_string())
}

fn erase(path: &str, format: Format, label: &str) -> zbus::Result<()> {
    const UDISKS: &str = "org.freedesktop.UDisks2";
    let bus = Connection::system()?;
    let name = path.trim_start_matches("/dev/");
    let block = format!("/org/freedesktop/UDisks2/block_devices/{name}");
    let interface = |name: &str| format!("{UDISKS}.{name}");
    let nothing = HashMap::<&str, Value>::new();
    // The list of parts in the way that all computers understand.
    let kind = "dos";
    let arguments = (kind, &nothing);
    bus.call_method(
        Some(UDISKS),
        &*block,
        Some(&*interface("Block")),
        "Format",
        &arguments,
    )?;
    let mut options = HashMap::from([("update-partition-type", Value::from(true))]);
    let label = clean_label(label, format);
    if !label.is_empty() {
        options.insert("label", label.into());
    }
    if format == Format::Ext4 {
        // Or only the administrator could save files on it.
        options.insert("take-ownership", true.into());
    }
    // Zero means the first place that is free, and as large as possible.
    let arguments = (0u64, 0u64, "", "", &nothing, format.id(), options);
    let table = interface("PartitionTable");
    let method = "CreatePartitionAndFormat";
    let reply = bus.call_method(Some(UDISKS), &*block, Some(&*table), method, &arguments)?;
    let _: OwnedObjectPath = reply.body().deserialize()?;
    Ok(())
}

/// The folders in `folder` that need the most space, the largest first. This
/// takes a while.
pub fn largest(folder: &Path, count: usize) -> Vec<(PathBuf, u64)> {
    let Ok(device) = folder.metadata().map(|data| data.dev()) else {
        return Vec::new();
    };
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut sizes: Vec<(PathBuf, u64)> = entries
        .map(|entry| (entry.path(), size_of(&entry.path(), device)))
        .collect();
    sizes.sort_by_key(|(_, size)| std::cmp::Reverse(*size));
    sizes.truncate(count);
    sizes
}

/// Without following links, and without other disks.
fn size_of(path: &Path, device: u64) -> u64 {
    let mut waiting = vec![path.to_path_buf()];
    let mut size = 0;
    while let Some(path) = waiting.pop() {
        let Ok(data) = path.symlink_metadata() else {
            continue;
        };
        if data.dev() != device {
            continue;
        }
        // Always counted in this unit.
        size += data.blocks() * 512;
        if data.is_dir() {
            let entries = fs::read_dir(&path).into_iter().flatten().flatten();
            waiting.extend(entries.map(|entry| entry.path()));
        }
    }
    size
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISKS: &str = r#"{"blockdevices": [
        {"path":"/dev/sda","label":null,"model":"SD/MMC","size":0,"fstype":null,"fsused":null,
         "fssize":null,"mountpoints":[],"rm":true,"type":"disk"},
        {"path":"/dev/sdb","label":null,"model":"Stick ","size":8000,"fstype":null,"fsused":null,
         "fssize":null,"mountpoints":[null],"rm":true,"type":"disk","children":[
            {"path":"/dev/sdb1","label":"PHOTOS","model":null,"size":7900,"fstype":"vfat",
             "fsused":100,"fssize":7800,"mountpoints":["/run/media/jan/PHOTOS"],"rm":true,
             "type":"part"}]},
        {"path":"/dev/sdc","label":null,"model":"Live","size":9000,"fstype":null,"fsused":null,
         "fssize":null,"mountpoints":[],"rm":true,"type":"disk","children":[
            {"path":"/dev/sdc1","label":null,"model":null,"size":8900,"fstype":"crypto_LUKS",
             "fsused":null,"fssize":null,"mountpoints":[],"rm":true,"type":"part",
             "children":[{"path":"/dev/mapper/root","label":null,"model":null,"size":8800,
             "fstype":"ext4","fsused":1,"fssize":2,"mountpoints":["/"],"rm":false,
             "type":"crypt"}]}]},
        {"path":"/dev/loop0","label":null,"model":null,"size":5,"fstype":null,"fsused":null,
         "fssize":null,"mountpoints":[],"rm":false,"type":"loop"}]}"#;

    #[test]
    fn only_drives_without_the_system_can_be_erased() {
        let disks = parse(DISKS).unwrap();
        let short: Vec<_> = (disks.iter())
            .map(|disk| (disk.model.as_str(), disk.removable, disk.parts.len()))
            .collect();
        // The system runs from the second one, inside of an encrypted part.
        assert_eq!(short, [("Stick", true, 1), ("Live", false, 2)]);
        assert_eq!(disks[0].parts[0].name(), "PHOTOS");
        assert!(disks[0].parts[0].can_open() && !disks[1].parts[0].can_open());
        assert!(parse("").is_err());
        // Another stick of the same kind isn't the same one.
        let other = DISKS.replace(
            "\"fstype\":\"vfat\"",
            "\"uuid\":\"1-2\",\"fstype\":\"vfat\"",
        );
        let other = parse(&other).unwrap();
        assert!(disks[0].is_same(&disks[0]) && !disks[0].is_same(&other[0]));
        // A second disk inside of the computer.
        let inside = r#"{"blockdevices": [{"path":"/dev/sdz","size":9,"rm":false,
            "tran":"sata","type":"disk"}]}"#;
        assert!(!parse(inside).unwrap()[0].removable);
        assert!(parse(&inside.replace("sata", "usb")).unwrap()[0].removable);
    }

    #[test]
    fn a_disk_that_is_gone_is_not_erased() {
        let disk = Disk {
            path: "/dev/does-not-exist".into(),
            removable: true,
            ..Default::default()
        };
        assert!(format(&disk, Format::Ext4, "x").is_err());
    }

    #[test]
    fn labels() {
        assert_eq!(clean_label("My photos/2024!", Format::Fat32), "MY PHOTOS20");
        assert_eq!(clean_label(" a\n", Format::Ext4), "a");
    }

    #[test]
    fn sizes_of_folders() {
        let folder = std::env::temp_dir().join(format!("disks-{}", std::process::id()));
        fs::create_dir_all(folder.join("large/deep")).unwrap();
        fs::create_dir_all(folder.join("small")).unwrap();
        fs::write(folder.join("large/deep/file"), vec![1; 300_000]).unwrap();
        // A circle must not make it run forever.
        std::os::unix::fs::symlink("..", folder.join("small/up")).unwrap();
        let sizes = largest(&folder, 5);
        assert_eq!(sizes[0].0, folder.join("large"));
        assert_eq!(sizes.len(), 2);
        fs::remove_dir_all(folder).unwrap();
    }
}
