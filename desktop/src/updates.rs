// SPDX-License-Identifier: GPL-3.0-only

//! Asks GitHub if there is a newer version of the desktop. The script
//! `rusty-update` installs it, in a terminal, as it asks for the password.
//!
//! Nothing about the computer is sent: it is the same as opening the page
//! "latest release" in a browser. The address it leads to ends in the version.

use std::{
    env, fmt,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};

use crate::{apps, modules};

const LATEST: &str = "https://github.com/hans-1337/rusty-desktop/releases/latest";
const PAGES: &str = "https://github.com/hans-1337/rusty-desktop/releases/tag/v";
/// After logging in, other things are more important.
const FIRST_WAIT: Duration = Duration::from_secs(10);
/// Wi-Fi may need a while, or someone has to type its password first.
const NEXT_WAIT: Duration = Duration::from_secs(60);
const TRIES: u32 = 10;

/// Like 0.4.1. The first number counts the most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    fn parse(text: &str) -> Option<Self> {
        let numbers: Option<Vec<u32>> = text.split('.').map(|part| part.parse().ok()).collect();
        Some(Version(numbers?.try_into().ok()?))
    }

    /// The one that is running.
    fn own() -> Option<Self> {
        Self::parse(env!("CARGO_PKG_VERSION"))
    }

    /// What changed in it.
    pub fn show_page(self) {
        apps::start_command(&["xdg-open".into(), format!("{PAGES}{self}")]);
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [first, second, third] = self.0;
        write!(f, "{first}.{second}.{third}")
    }
}

/// The script lies next to this program. Not if someone only tries out what they
/// have just built: then, there is nothing to update.
fn script() -> Option<PathBuf> {
    let script = env::current_exe().ok()?.with_file_name("rusty-update");
    script.is_file().then_some(script)
}

pub fn is_installed() -> bool {
    script().is_some()
}

/// The newer version, if there is one.
pub fn look() -> Result<Option<Version>> {
    let output = Command::new("curl")
        .args(["--silent", "--show-error", "--fail", "--head"])
        .args(["--proto", "=https", "--max-time", "20"])
        .args(["--output", "/dev/null", "--write-out", "%{redirect_url}"])
        .arg(LATEST)
        .stdin(Stdio::null())
        .output()
        .context("curl is missing")?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    let address = String::from_utf8_lossy(&output.stdout);
    let latest = version_of(&address).context("GitHub gave an unexpected answer")?;
    Ok(Some(latest).filter(|latest| Version::own().is_some_and(|own| *latest > own)))
}

fn version_of(address: &str) -> Option<Version> {
    Version::parse(address.trim().strip_prefix(PAGES)?)
}

/// Looks once after logging in. Without internet, it tries again for a while.
pub fn look_at_startup() -> Option<Version> {
    if !is_installed() {
        return None;
    }
    thread::sleep(FIRST_WAIT);
    for left in (0..TRIES).rev() {
        match look() {
            Ok(newer) => return newer,
            Err(err) if left == 0 => eprintln!("Couldn't look for updates: {err:#}"),
            Err(_) => thread::sleep(NEXT_WAIT),
        }
    }
    None
}

/// Opens a terminal that installs the newest version.
pub fn install() {
    if let Some(script) = script() {
        let mut command = modules::in_terminal();
        command.extend([script.to_string_lossy().into(), "--window".into()]);
        apps::start_command(&command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_their_numbers() {
        let version = |text| Version::parse(text).unwrap();
        assert!(version("0.4.10") > version("0.4.9"));
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert!(version("0.4.1") == version("0.4.1"));
        assert_eq!(version("0.4.10").to_string(), "0.4.10");
    }

    #[test]
    fn the_own_version_can_be_read() {
        assert!(Version::own().is_some());
    }

    #[test]
    fn only_a_real_version_counts() {
        let address = |end: &str| format!("https://github.com/hans-1337/rusty-desktop/{end}");
        let newer = version_of(&address("releases/tag/v0.5.0"));
        assert_eq!(newer, Version::parse("0.5.0"));
        // Without a release, GitHub leads to the list of all.
        for end in [
            "releases",
            "releases/tag/v",
            "releases/tag/v1.2",
            "releases/tag/v1.2.x",
        ] {
            assert_eq!(version_of(&address(end)), None, "{end}");
        }
        assert_eq!(version_of("https://example.com/releases/tag/v9.0.0"), None);
        assert_eq!(version_of(""), None);
    }
}
