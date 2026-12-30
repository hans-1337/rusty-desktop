// SPDX-License-Identifier: GPL-3.0-only

//! Shares the internet of this computer over Wi-Fi.

use std::{collections::HashMap, io::Read};

use zbus::{
    blocking::Connection,
    zvariant::{ObjectPath, Value},
};

use super::{network, output, run};
use crate::{lang::t, modules::installed};

/// How NetworkManager calls the connection.
const NAME: &str = "rusty-desktop hotspot";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hotspot {
    pub on: bool,
    /// The program that gives other devices their addresses is there.
    pub ready: bool,
    pub name: String,
    pub password: String,
    /// There was one before, with this name and password.
    pub saved: bool,
}

pub fn read() -> Hotspot {
    // The secrets are only shown to the user who made the connection.
    let fields = "802-11-wireless.ssid,802-11-wireless-security.psk,GENERAL.STATE";
    let saved = output(
        "nmcli",
        &["-s", "-t", "-f", fields, "connection", "show", NAME],
    );
    let hotspot = parse(&saved.unwrap_or_default());
    Hotspot {
        ready: ["dnsmasq", "/usr/sbin/dnsmasq"].into_iter().any(installed),
        saved: !hotspot.name.is_empty() && !hotspot.password.is_empty(),
        name: match hotspot.name.is_empty() {
            true => computer_name(),
            false => hotspot.name,
        },
        password: match hotspot.password.is_empty() {
            true => new_password(),
            false => hotspot.password,
        },
        ..hotspot
    }
}

fn parse(text: &str) -> Hotspot {
    let mut hotspot = Hotspot::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key {
            "802-11-wireless.ssid" => hotspot.name = value.into(),
            "802-11-wireless-security.psk" => hotspot.password = value.into(),
            "GENERAL.STATE" => hotspot.on = value == "activated",
            _ => {}
        }
    }
    hotspot
}

fn computer_name() -> String {
    let name = std::fs::read_to_string("/etc/hostname").unwrap_or_default();
    match name.trim() {
        "" => "Rusty".into(),
        name => name.chars().take(32).collect(),
    }
}

/// Easy to type: letters that look alike are missing.
fn new_password() -> String {
    const LETTERS: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz23456789x";
    let bytes = random::<12>();
    bytes.map_or(String::new(), |bytes| {
        let letter = |byte: &u8| LETTERS[(byte % 32) as usize] as char;
        bytes.iter().map(letter).collect()
    })
}

/// From the kernel, good enough for secrets.
pub fn random<const COUNT: usize>() -> std::io::Result<[u8; COUNT]> {
    let mut bytes = [0; COUNT];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// What is wrong with it, if anything.
pub fn check(name: &str, password: &str) -> Option<&'static str> {
    if name.is_empty() || name.len() > 32 {
        return Some(t(
            "The name needs 1 to 32 characters",
            "Název musí mít 1 až 32 znaků",
        ));
    }
    let fine = password
        .chars()
        .all(|char| char == ' ' || char.is_ascii_graphic());
    if !(8..=63).contains(&password.len()) || !fine {
        return Some(t(
            "The password needs 8 to 63 letters or numbers, without accents",
            "Heslo musí mít 8 až 63 písmen nebo číslic, bez háčků a čárek",
        ));
    }
    None
}

pub fn start(name: &str, password: &str) -> Result<(), String> {
    if let Some(problem) = check(name, password) {
        return Err(problem.into());
    }
    // An old one with another password. There may be none.
    let _ = run("nmcli", &["connection", "delete", "id", NAME]);
    let failed = |err: Box<dyn std::error::Error>| err.to_string();
    let bus = Connection::system().map_err(|err| err.to_string())?;
    let device = network::wifi_device(&bus).map_err(failed)?;
    let settings = HashMap::from([
        (
            "connection",
            HashMap::from([
                ("id", Value::from(NAME)),
                ("type", "802-11-wireless".into()),
                ("autoconnect", false.into()),
            ]),
        ),
        (
            "802-11-wireless",
            HashMap::from([
                ("ssid", Value::from(name.as_bytes().to_vec())),
                ("mode", "ap".into()),
            ]),
        ),
        (
            // Only WPA2 with its good encryption. All devices know it.
            "802-11-wireless-security",
            HashMap::from([
                ("key-mgmt", Value::from("wpa-psk")),
                ("proto", vec!["rsn"].into()),
                ("pairwise", vec!["ccmp"].into()),
                ("group", vec!["ccmp"].into()),
                ("psk", password.into()),
            ]),
        ),
        ("ipv4", HashMap::from([("method", Value::from("shared"))])),
        ("ipv6", HashMap::from([("method", Value::from("ignore"))])),
    ]);
    let nothing = ObjectPath::from_static_str_unchecked("/").into();
    match network::start(&bus, settings, &device, &nothing).map_err(failed)? {
        true => Ok(()),
        false => Err(t(
            "The hotspot didn't start. Not every Wi-Fi card can do this.",
            "Hotspot se nespustil. Ne každá karta Wi-Fi to umí.",
        )
        .into()),
    }
}

pub fn stop() -> Result<(), String> {
    run("nmcli", &["connection", "down", "id", NAME])
}

/// Phones connect when they see this as a QR code.
pub fn code(name: &str, password: &str) -> String {
    let safe = |text: &str| -> String {
        let escaped = |char: char| match char {
            '\\' | ';' | ',' | ':' | '"' => format!("\\{char}"),
            _ => char.to_string(),
        };
        text.chars().map(escaped).collect()
    };
    format!("WIFI:T:WPA;S:{};P:{};;", safe(name), safe(password))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings() {
        let text = "802-11-wireless.ssid:Café\n802-11-wireless-security.psk:a:b\n\
                    GENERAL.STATE:activated\n";
        let hotspot = parse(text);
        assert_eq!((hotspot.name.as_str(), hotspot.on), ("Café", true));
        assert_eq!(hotspot.password, "a:b");
        assert_eq!(parse(""), Hotspot::default());
    }

    #[test]
    fn names_and_passwords() {
        assert_eq!(check("Home", &new_password()), None);
        assert_ne!(new_password(), new_password());
        assert!(check("", "12345678").is_some());
        assert!(check("Home", "1234567").is_some());
        assert!(check("Home", "příliš žluťoučký").is_some());
        assert_eq!(code("a;b", r"c\d"), r"WIFI:T:WPA;S:a\;b;P:c\\d;;");
    }
}
