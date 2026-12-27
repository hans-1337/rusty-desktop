// SPDX-License-Identifier: GPL-3.0-only

//! How busy the computer is, for the widget on the desktop.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

/// Everything that counts up: `Meter::read` compares it with the last time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Counters {
    /// Time that the processor worked, and all time.
    busy: u64,
    all: u64,
    received: u64,
    sent: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Load {
    /// From 0.0 to 1.0.
    pub processor: f32,
    pub memory: f32,
    /// In bytes: used, all.
    pub memory_bytes: (u64, u64),
    pub disk: f32,
    pub disk_bytes: (u64, u64),
    /// In degrees Celsius.
    pub temperature: Option<f32>,
    /// Bytes per second.
    pub down: f32,
    pub up: f32,
}

#[derive(Default)]
pub struct Meter {
    last: Option<(Instant, Counters)>,
    /// The file with the temperature of the processor.
    sensor: Option<Option<PathBuf>>,
    pub load: Load,
    /// How busy the processor was, the newest value last.
    pub history: Vec<f32>,
}

const HISTORY: usize = 60;

impl Meter {
    pub fn read(&mut self) {
        let read = |file: &str| fs::read_to_string(file).unwrap_or_default();
        let now = Instant::now();
        let mut counters = processor(&read("/proc/stat"));
        (counters.received, counters.sent) = network(&read("/proc/net/dev"));
        let load = &mut self.load;
        if let Some((time, last)) = self.last.replace((now, counters)) {
            let all = counters.all.saturating_sub(last.all).max(1);
            load.processor = counters.busy.saturating_sub(last.busy) as f32 / all as f32;
            let seconds = (now - time).as_secs_f32().max(0.1);
            // A network that went away takes its count with it.
            let speed = |new: u64, old: u64| new.saturating_sub(old) as f32 / seconds;
            load.down = speed(counters.received, last.received);
            load.up = speed(counters.sent, last.sent);
            self.history.push(load.processor);
            if self.history.len() > HISTORY {
                self.history.remove(0);
            }
        }
        load.memory_bytes = memory(&read("/proc/meminfo"));
        if let Ok(disk) = rustix::fs::statvfs("/") {
            // What only the administrator can use counts as used.
            let all = disk.f_blocks * disk.f_frsize;
            load.disk_bytes = (all - disk.f_bavail * disk.f_frsize, all);
        }
        let part = |(used, all): (u64, u64)| used as f32 / all.max(1) as f32;
        load.memory = part(load.memory_bytes);
        load.disk = part(load.disk_bytes);
        let sensor = self
            .sensor
            .get_or_insert_with(|| sensor(Path::new("/sys/class/hwmon")));
        load.temperature = sensor.as_ref().and_then(|file| {
            let text = fs::read_to_string(file).ok()?;
            Some(text.trim().parse::<f32>().ok()? / 1000.0)
        });
    }
}

fn processor(stat: &str) -> Counters {
    let line = stat.lines().next().unwrap_or_default();
    let times: Vec<u64> = (line.split_whitespace().skip(1))
        .filter_map(|time| time.parse().ok())
        .collect();
    // The times for guests are a part of the first two.
    let all: u64 = times.iter().take(8).sum();
    let idle: u64 = times.iter().skip(3).take(2).sum();
    Counters {
        busy: all - idle,
        all,
        ..Default::default()
    }
}

/// Used and all, in bytes.
fn memory(info: &str) -> (u64, u64) {
    let get = |name: &str| {
        let line = info.lines().find_map(|line| line.strip_prefix(name));
        let number = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
        number.unwrap_or(0) * 1024
    };
    let all = get("MemTotal:");
    (all.saturating_sub(get("MemAvailable:")), all)
}

/// Received and sent bytes of all real networks.
fn network(devices: &str) -> (u64, u64) {
    let mut sum = (0, 0);
    for line in devices.lines() {
        let Some((name, numbers)) = line.split_once(':') else {
            continue;
        };
        let virtual_ones = ["lo", "docker", "veth", "br-", "virbr", "tun", "wg"];
        if virtual_ones
            .iter()
            .any(|start| name.trim().starts_with(start))
        {
            continue;
        }
        let mut numbers = numbers.split_whitespace().map(|text| text.parse::<u64>());
        sum.0 += numbers.next().and_then(Result::ok).unwrap_or(0);
        sum.1 += numbers.nth(7).and_then(Result::ok).unwrap_or(0);
    }
    sum
}

fn sensor(folder: &Path) -> Option<PathBuf> {
    // Intel, AMD, small boards, and what is left.
    let names = ["coretemp", "k10temp", "zenpower", "cpu_thermal", "acpitz"];
    let sensors: Vec<(String, PathBuf)> = (fs::read_dir(folder).ok()?.flatten())
        .filter_map(|sensor| {
            let name = fs::read_to_string(sensor.path().join("name")).ok()?;
            Some((name.trim().to_string(), sensor.path().join("temp1_input")))
        })
        .filter(|(_, file)| file.exists())
        .collect();
    names.iter().find_map(|name| {
        let found = sensors.iter().find(|(other, _)| other == name)?;
        Some(found.1.clone())
    })
}

/// "3.4 GB", or "120 kB".
pub fn size(bytes: f32) -> String {
    let units = ["B", "kB", "MB", "GB", "TB"];
    let mut value = bytes;
    let mut unit = 0;
    while value >= 999.5 && unit < units.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    match value < 9.95 && unit > 1 {
        true => format!("{value:.1} {}", units[unit]),
        false => format!("{value:.0} {}", units[unit]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_the_files_of_linux() {
        let times = processor("cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 1 1 1");
        assert_eq!((times.busy, times.all), (150, 1000));
        let memory = memory("MemTotal:  1000 kB\nMemFree: 1 kB\nMemAvailable:   400 kB\n");
        assert_eq!(memory, (600 * 1024, 1000 * 1024));
        let devices = "Inter-|   Receive\n face |bytes packets\n    lo: 5 0 0 0 0 0 0 0 5 0\n\
                       wlan0: 1000 1 0 0 0 0 0 0 200 1 0 0\n  eth0: 10 1 0 0 0 0 0 0 20 1 0 0\n";
        assert_eq!(network(devices), (1010, 220));
        // Files that don't exist, on a strange computer.
        assert_eq!(processor(""), Counters::default());
        assert_eq!(network(""), (0, 0));
    }

    #[test]
    fn sizes() {
        assert_eq!(size(0.0), "0 B");
        assert_eq!(size(1200.0), "1 kB");
        assert_eq!(size(3_400_000_000.0), "3.4 GB");
        assert_eq!(size(999_900.0), "1.0 MB");
        assert_eq!(size(16_800_000_000.0), "17 GB");
    }

    #[test]
    fn this_computer() {
        let mut meter = Meter::default();
        meter.read();
        std::thread::sleep(std::time::Duration::from_millis(120));
        meter.read();
        assert!((0.0..=1.0).contains(&meter.load.processor));
        assert!(meter.load.memory > 0.0 && meter.load.memory < 1.0);
        assert_eq!(meter.history.len(), 1);
    }
}
