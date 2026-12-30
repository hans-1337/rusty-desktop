// SPDX-License-Identifier: GPL-3.0-only

//! Laptops with two batteries, such as some ThinkPads, empty one of them after
//! the other. Some don't manage to change over and turn off without a warning,
//! although the second battery is full. `rusty-battery` changes over earlier.
//! It is a small service, because only the administrator may do that.
//!
//! This file decides, and reads and writes the files of the kernel.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub const SETTINGS: &str = "/etc/rusty-desktop/battery.toml";
pub const SUPPLIES: &str = "/sys/class/power_supply";
/// Below this, the computer could turn off at any moment.
pub const DANGER: u32 = 3;

/// In percent, enough for a night and more.
const SLEEP_RESERVE: u32 = 20;

const FORCE: &str = "force-discharge";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// In percent: below this, the other battery is used.
    pub switch_at: u32,
    /// If changing over doesn't work: shut down properly before the battery is
    /// empty, instead of just turning off.
    pub shut_down: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            on: true,
            switch_at: 20,
            shut_down: true,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        let text = fs::read_to_string(SETTINGS).unwrap_or_default();
        toml::from_str::<Self>(&text).unwrap_or_default().checked()
    }

    pub fn save(&self) -> io::Result<()> {
        let path = Path::new(SETTINGS);
        fs::create_dir_all(path.parent().unwrap_or(path))?;
        let text = toml::to_string(self).map_err(io::Error::other)?;
        // Never half a file.
        let new = path.with_extension("new");
        fs::write(&new, text)?;
        fs::rename(new, path)
    }

    pub fn checked(mut self) -> Self {
        self.switch_at = self.switch_at.clamp(10, 50);
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pack {
    pub folder: PathBuf,
    /// In percent.
    pub level: u32,
    /// Millionths of a watt hour.
    pub energy: u64,
    pub discharging: bool,
    /// The computer was told to use this one.
    pub chosen: bool,
}

impl Pack {
    pub fn name(&self) -> String {
        let name = self.folder.file_name().unwrap_or_default();
        name.to_string_lossy().into()
    }

    pub fn choose(&self, chosen: bool) -> io::Result<()> {
        let text = if chosen { FORCE } else { "auto" };
        fs::write(self.folder.join("charge_behaviour"), text)
    }
}

/// The batteries that the computer can be told to use.
pub fn packs(folder: impl AsRef<Path>) -> Vec<Pack> {
    let supplies = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut packs: Vec<Pack> = supplies.filter_map(|supply| pack(supply.path())).collect();
    packs.sort_by_key(Pack::name);
    packs
}

fn pack(folder: PathBuf) -> Option<Pack> {
    let read = |name: &str| {
        let text = fs::read_to_string(folder.join(name)).ok()?;
        Some(text.trim().to_string())
    };
    let behaviour = read("charge_behaviour")?;
    if read("type")? != "Battery"
        || read("present").as_deref() == Some("0")
        || !behaviour.contains(FORCE)
    {
        return None;
    }
    Some(Pack {
        level: read("capacity")?.parse().ok()?,
        energy: (read("energy_now").or(read("charge_now")))
            .and_then(|energy| energy.parse().ok())
            .unwrap_or(0),
        discharging: read("status").as_deref() == Some("Discharging"),
        // The kernel puts brackets around the current one.
        chosen: behaviour.contains("[force-discharge]"),
        folder,
    })
}

/// Whether the computer gets its power from a cable.
pub fn plugged_in(folder: impl AsRef<Path>) -> bool {
    let supplies = fs::read_dir(folder).into_iter().flatten().flatten();
    supplies.map(|supply| supply.path()).any(|supply| {
        let read = |name: &str| fs::read_to_string(supply.join(name)).unwrap_or_default();
        read("type").trim() != "Battery" && read("online").trim() == "1"
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Everything is fine as it is.
    Stay,
    /// Use this one, by its place in the list.
    Use(usize),
    /// The computer decides by itself.
    LetGo,
}

/// What to do while running on battery.
pub fn decide(packs: &[Pack], switch_at: u32) -> Decision {
    if packs.len() < 2 {
        return Decision::LetGo;
    }
    let Some(now) = packs.iter().position(|pack| pack.discharging) else {
        // Just unplugged, or it can't tell. It will next time.
        return Decision::Stay;
    };
    let level = packs[now].level;
    let others = (0..packs.len()).filter(|index| *index != now);
    let Some(best) = others.max_by_key(|index| packs[*index].level) else {
        return Decision::Stay;
    };
    let other = packs[best].level;
    let better = if level > switch_at {
        false
    } else if other > switch_at {
        true
    } else {
        // Both are low. Taking turns keeps both of them away from empty.
        let step = if level <= 2 * DANGER { 1 } else { 3 };
        other >= level + step
    };
    match better {
        true => Decision::Use(best),
        false => Decision::Stay,
    }
}

/// Changing over didn't work, and the battery in use is about to be empty.
pub fn is_stuck(packs: &[Pack]) -> bool {
    packs.iter().any(|pack| {
        pack.discharging
            && pack.level <= DANGER
            && packs.iter().any(|other| other.level > pack.level + DANGER)
    })
}

/// The one that has to be chosen before the computer sleeps, as nobody watches
/// the batteries then. A chosen battery isn't charged, even if somebody plugs the
/// computer in meanwhile. So that is only done if the one in use could get empty.
pub fn for_sleep(packs: &[Pack], switch_at: u32) -> Option<usize> {
    let now = packs.iter().position(|pack| pack.discharging)?;
    let best = (0..packs.len()).max_by_key(|index| packs[*index].energy)?;
    let could_get_empty = packs[now].level <= switch_at + SLEEP_RESERVE;
    (best != now && could_get_empty).then_some(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two(first: (u32, bool), second: (u32, bool)) -> Vec<Pack> {
        let pack = |name: &str, (level, discharging): (u32, bool)| Pack {
            folder: name.into(),
            level,
            energy: level as u64,
            discharging,
            chosen: false,
        };
        vec![pack("BAT0", first), pack("BAT1", second)]
    }

    #[test]
    fn changes_over_in_time() {
        use Decision::*;
        for (first, second, decision) in [
            ((90, true), (95, false), Stay),
            ((21, true), (95, false), Stay),
            ((20, true), (95, false), Use(1)),
            ((95, false), (12, true), Use(0)),
            // What happened on the 29th of December.
            ((0, false), (97, true), Stay),
            // Both are low.
            ((18, true), (20, false), Stay),
            ((17, true), (20, false), Use(1)),
            ((4, true), (5, false), Use(1)),
            ((4, true), (4, false), Stay),
            ((50, false), (50, false), Stay),
        ] {
            assert_eq!(
                decide(&two(first, second), 20),
                decision,
                "{first:?} {second:?}"
            );
        }
        assert_eq!(decide(&two((5, true), (90, false))[..1], 20), LetGo);
    }

    /// Until both are empty: never one of them long before the other.
    #[test]
    fn a_whole_day() {
        for (first, second) in [(100, 97), (30, 100), (100, 5), (19, 19)] {
            let mut packs = two((first, true), (second, false));
            let mut changes = 0;
            while packs.iter().any(|pack| pack.level > DANGER) {
                if let Decision::Use(new) = decide(&packs, 20) {
                    changes += 1;
                    for (index, pack) in packs.iter_mut().enumerate() {
                        pack.discharging = index == new;
                    }
                }
                let now = packs.iter_mut().find(|pack| pack.discharging).unwrap();
                now.level -= 1;
                assert!(!is_stuck(&packs), "{packs:?}");
            }
            assert!(changes < 25, "{changes}");
        }
        assert!(is_stuck(&two((3, true), (97, false))));
        assert!(!is_stuck(&two((3, true), (5, false))));
    }

    #[test]
    fn reads_the_kernel() {
        let folder = std::env::temp_dir().join(format!("packs-test-{}", std::process::id()));
        let add = |name: &str, files: &[(&str, &str)]| {
            fs::create_dir_all(folder.join(name)).unwrap();
            for (file, text) in files {
                fs::write(folder.join(name).join(file), format!("{text}\n")).unwrap();
            }
        };
        let battery = |level, status, behaviour| {
            [
                ("type", "Battery"),
                ("capacity", level),
                ("energy_now", "25890000"),
                ("status", status),
                ("charge_behaviour", behaviour),
            ]
        };
        add("AC", &[("type", "Mains"), ("online", "0")]);
        let auto = "[auto] inhibit-charge force-discharge";
        add("BAT1", &battery("97", "Discharging", auto));
        let forced = "auto inhibit-charge [force-discharge]";
        add("BAT0", &battery("0", "Not charging", forced));
        // This one can't be told anything.
        add("BAT2", &battery("50", "Unknown", "[auto]"));
        add("mouse", &[("type", "Battery"), ("capacity", "50")]);

        let packs = packs(&folder);
        assert_eq!(packs.len(), 2);
        assert_eq!((packs[0].name().as_str(), packs[0].level), ("BAT0", 0));
        assert!(packs[0].chosen && !packs[0].discharging);
        assert!(!packs[1].chosen && packs[1].discharging);
        assert!(!plugged_in(&folder));
        packs[1].choose(true).unwrap();
        let written = fs::read_to_string(folder.join("BAT1/charge_behaviour")).unwrap();
        assert_eq!(written, "force-discharge");
        add("AC", &[("online", "1")]);
        assert!(plugged_in(&folder));
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn settings() {
        let settings: Settings = toml::from_str("switch_at = 3").unwrap();
        assert_eq!(settings.checked().switch_at, 10);
        let text = toml::to_string(&Settings::default()).unwrap();
        assert_eq!(
            toml::from_str::<Settings>(&text).unwrap(),
            Settings::default()
        );
    }

    #[test]
    fn a_night_of_sleep() {
        // The one in use lasts: both can be charged if the cable comes.
        assert_eq!(for_sleep(&two((80, true), (90, false)), 20), None);
        assert_eq!(for_sleep(&two((30, true), (90, false)), 20), Some(1));
        // There is nothing better.
        assert_eq!(for_sleep(&two((30, true), (10, false)), 20), None);
        assert_eq!(for_sleep(&two((30, false), (90, false)), 20), None);
        assert_eq!(for_sleep(&two((5, true), (90, false))[..1], 20), None);
    }
}
