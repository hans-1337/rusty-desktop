// SPDX-License-Identifier: GPL-3.0-only

//! Lists to choose from: keyboard layouts, languages and time zones. And the
//! changes to the system's language and clock, which ask for the password.

use std::fs;

use super::{output, run};

/// Pairs of a layout as in the settings, like "cz(qwerty)", and its name.
pub fn keyboard_layouts() -> Vec<(String, String)> {
    let text = fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").unwrap_or_default();
    parse_layouts(&text)
}

fn parse_layouts(text: &str) -> Vec<(String, String)> {
    let mut section = "";
    let mut layouts = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("! ") {
            section = name.trim();
            continue;
        }
        let Some((code, name)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let name = name.trim();
        match section {
            "layout" => layouts.push((code.to_string(), name.to_string())),
            "variant" => {
                if let Some((layout, name)) = name.split_once(": ") {
                    layouts.push((format!("{layout}({code})"), name.into()));
                }
            }
            _ => {}
        }
    }
    layouts.sort_by_cached_key(|(_, name)| name.to_lowercase());
    layouts
}

/// What to show on the taskbar: "CZ" for "cz(qwerty)".
pub fn short_layout(layout: &str) -> String {
    crate::cosmic::split(layout).0.to_uppercase()
}

pub fn time_zones() -> Vec<String> {
    let zones = output("timedatectl", &["list-timezones"]).unwrap_or_default();
    zones.lines().map(String::from).collect()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clock {
    pub zone: String,
    /// The time comes from the internet.
    pub automatic: bool,
}

pub fn clock() -> Clock {
    let text = output("timedatectl", &["show"]).unwrap_or_default();
    let get = |name| (text.lines()).find_map(|line: &str| line.strip_prefix(name));
    Clock {
        zone: get("Timezone=").unwrap_or_default().into(),
        automatic: get("NTP=") == Some("yes"),
    }
}

pub fn set_time_zone(zone: &str) -> Result<(), String> {
    run("timedatectl", &["set-timezone", zone])
}

pub fn set_automatic_time(on: bool) -> Result<(), String> {
    run(
        "timedatectl",
        &["set-ntp", if on { "true" } else { "false" }],
    )
}

/// `time` is like "2026-12-25 14:30".
pub fn set_time(time: &str) -> Result<(), String> {
    run("timedatectl", &["set-time", time])
}

/// The language of apps, like "cs_CZ.UTF-8".
pub fn system_language() -> String {
    let status = output("localectl", &["status"]).unwrap_or_default();
    let language = status
        .split_whitespace()
        .find_map(|word| word.strip_prefix("LANG="));
    language.unwrap_or_default().into()
}

/// The languages that are ready to use, and all others that could be added.
pub fn languages() -> (Vec<String>, Vec<String>) {
    let ready: Vec<String> = output("localectl", &["list-locales"])
        .unwrap_or_default()
        .lines()
        .filter(|name| name.contains('_'))
        .map(String::from)
        .collect();
    let all = fs::read_to_string("/usr/share/i18n/SUPPORTED").unwrap_or_default();
    let more = all
        .lines()
        .filter_map(|line| line.strip_suffix(" UTF-8"))
        .filter(|name| name.ends_with(".UTF-8") && is_language(name))
        .filter(|name| !ready.iter().any(|ready| ready == name))
        .map(String::from)
        .collect();
    (ready, more)
}

/// Only letters, digits and "_.-@", because a command is built with it.
fn is_language(name: &str) -> bool {
    let allowed = |char: char| char.is_ascii_alphanumeric() || "_.-@".contains(char);
    !name.is_empty() && name.chars().all(allowed)
}

pub fn set_system_language(name: &str) -> Result<(), String> {
    run("localectl", &["set-locale", &format!("LANG={name}")])
}

/// Turns the language on in /etc/locale.gen and creates it. `$1` is its name.
const ADD_LANGUAGE: &str = r#"
file=${2:-/etc/locale.gen}
grep -qxF "$1 UTF-8" "$file" || printf '%s UTF-8\n' "$1" >> "$file" || exit 1
[ -n "$2" ] || locale-gen
"#;

pub fn add_language(name: &str) -> Result<(), String> {
    if !is_language(name) {
        return Err(format!("{name}?"));
    }
    run("pkexec", &["/bin/sh", "-c", ADD_LANGUAGE, "sh", name])?;
    set_system_language(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts() {
        let text = "! model\n  pc105 Generic\n\n! layout\n  us   English (US)\n  cz   Czech\n\
                    \n! variant\n  qwerty   cz: Czech (QWERTY)\n\n! option\n  grp  Switch\n";
        let layouts = parse_layouts(text);
        let codes: Vec<_> = layouts.iter().map(|(code, _)| code.as_str()).collect();
        assert_eq!(codes, ["cz", "cz(qwerty)", "us"]);
        assert_eq!(layouts[1].1, "Czech (QWERTY)");
        assert_eq!(short_layout("cz(qwerty)"), "CZ");
    }

    #[test]
    fn languages_are_added_once() {
        let file = std::env::temp_dir().join(format!("locale-test-{}", std::process::id()));
        fs::write(&file, "#cs_CZ.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\n").unwrap();
        let path = file.to_str().unwrap();
        for name in ["cs_CZ.UTF-8", "cs_CZ.UTF-8", "en_US.UTF-8"] {
            run("/bin/sh", &["-c", ADD_LANGUAGE, "sh", name, path]).unwrap();
        }
        let text = fs::read_to_string(&file).unwrap();
        fs::remove_file(&file).unwrap();
        assert_eq!(
            text,
            "#cs_CZ.UTF-8 UTF-8\nen_US.UTF-8 UTF-8\ncs_CZ.UTF-8 UTF-8\n"
        );
        assert!(!is_language("cs; rm"));
    }
}
