// SPDX-License-Identifier: GPL-3.0-only

//! Installs programs that some pages of the Settings app need, with whatever
//! this Linux uses for that.

use super::users::as_administrator;
use crate::{lang::t, modules::installed};

/// What to install and to turn on, under the name that each Linux has for it.
pub struct Needed {
    pub arch: &'static str,
    pub debian: &'static str,
    pub fedora: &'static str,
    /// A part of systemd that has to run, or nothing.
    pub service: &'static str,
}

/// For `hotspot.rs`: gives the other devices their addresses.
pub const HOTSPOT: Needed = Needed {
    arch: "dnsmasq",
    debian: "dnsmasq-base",
    fedora: "dnsmasq",
    service: "",
};

pub const PRINTING: Needed = Needed {
    arch: "cups cups-filters",
    debian: "cups",
    fedora: "cups",
    service: "cups.socket",
};

/// Asks for the password of an administrator.
pub fn install(needed: &Needed) -> Result<(), String> {
    let (command, names) = if installed("pacman") {
        ("pacman -S --needed --noconfirm", needed.arch)
    } else if installed("apt-get") {
        ("apt-get install -y", needed.debian)
    } else if installed("dnf") {
        ("dnf install -y", needed.fedora)
    } else {
        let text = t(
            "Please install this with your package manager:",
            "Nainstalujte to prosím svým správcem balíčků:",
        );
        return Err(format!("{text} {}", needed.arch));
    };
    // Both are fixed texts from above, nothing in here was typed in.
    let mut script = format!("set -e; {command} {names} >&2");
    if !needed.service.is_empty() {
        script += &format!("; systemctl enable --now {} >&2", needed.service);
    }
    as_administrator(&script, &[], "")
}
