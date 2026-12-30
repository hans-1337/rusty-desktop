// SPDX-License-Identifier: GPL-3.0-only

//! Printers, with CUPS. Most new ones in the same network show up on their own.

use super::{output, run};
use crate::modules::installed;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Printers {
    /// CUPS is installed.
    pub ready: bool,
    pub names: Vec<String>,
    /// The one that apps suggest.
    pub default: String,
    /// What waits to be printed: its number, and who prints it.
    pub jobs: Vec<(String, String)>,
}

pub fn read() -> Printers {
    if !installed("lpstat") {
        return Printers::default();
    }
    let ask = |what: &str| output("lpstat", &[what]).unwrap_or_default();
    parse(&ask("-e"), &ask("-d"), &ask("-o"))
}

fn parse(names: &str, default: &str, jobs: &str) -> Printers {
    // "system default destination: Office"
    let default = default
        .rsplit_once(": ")
        .map_or("", |(_, name)| name.trim());
    let jobs = jobs.lines().filter_map(|line| {
        let mut parts = line.split_whitespace();
        Some((parts.next()?.to_string(), parts.next()?.to_string()))
    });
    Printers {
        ready: true,
        names: names.lines().map(|name| name.trim().to_string()).collect(),
        default: default.into(),
        jobs: jobs.collect(),
    }
}

pub fn set_default(name: &str) -> Result<(), String> {
    run("lpoptions", &["-d", name])
}

pub fn cancel(job: &str) -> Result<(), String> {
    run("cancel", &["--", job])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cups_says() {
        let printers = parse(
            "Office\nHome_Laser\n",
            "system default destination: Home_Laser\n",
            "Office-12   jan   1024   Mon 1 Jan\n",
        );
        assert_eq!(printers.names, ["Office", "Home_Laser"]);
        assert_eq!(printers.default, "Home_Laser");
        assert_eq!(printers.jobs, [("Office-12".into(), "jan".into())]);
        assert!(
            parse("", "no system default destination\n", "")
                .default
                .is_empty()
        );
    }
}
