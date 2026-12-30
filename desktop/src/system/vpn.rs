// SPDX-License-Identifier: GPL-3.0-only

//! VPN connections, with NetworkManager.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use super::{network::fields, output, run};
use crate::{
    files::{newest, read_small, user_folder},
    lang::t,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Vpn {
    pub id: String,
    pub name: String,
    pub kind: &'static str,
    pub on: bool,
}

pub fn read() -> Vec<Vpn> {
    let list = "-t -f UUID,TYPE,ACTIVE,NAME connection show";
    let list = output("nmcli", &list.split(' ').collect::<Vec<_>>());
    parse(&list.unwrap_or_default())
}

fn parse(list: &str) -> Vec<Vpn> {
    let lines = list.lines().map(fields);
    let vpn = |line: Vec<String>| {
        let [id, kind, active, name] = <[String; 4]>::try_from(line).ok()?;
        let kind = match kind.as_str() {
            "wireguard" => "WireGuard",
            "vpn" => "VPN",
            _ => return None,
        };
        let on = active == "yes";
        Some(Vpn { id, name, kind, on })
    };
    lines.filter_map(vpn).collect()
}

/// The password goes through a pipe, so that nobody sees it in the command line.
pub fn switch(id: &str, on: bool, password: &str) -> Result<(), String> {
    if !on {
        return run("nmcli", &["connection", "down", "uuid", id]);
    }
    if password.is_empty() {
        return run("nmcli", &["connection", "up", "uuid", id]);
    }
    if password.contains(['\n', '\r']) {
        return Err(t(
            "The password has a line break",
            "Heslo obsahuje konec řádku",
        )
        .into());
    }
    let arguments = ["connection", "up", "uuid", id, "passwd-file", "/dev/stdin"];
    let mut child = Command::new("nmcli")
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| err.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        // If it doesn't read this, it says why below.
        let _ = writeln!(stdin, "vpn.secrets.password:{password}");
    }
    let output = child.wait_with_output().map_err(|err| err.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    Err(text.lines().next().unwrap_or("nmcli").into())
}

/// Files in the folder for downloads that look like a VPN, the newest first.
pub fn downloads() -> Vec<PathBuf> {
    newest(&user_folder("DOWNLOAD", "Downloads"), 4, is_vpn)
}

fn is_vpn(path: &Path) -> bool {
    match path.extension().and_then(|end| end.to_str()) {
        Some("ovpn") => true,
        // Many other programs have files with this ending.
        Some("conf") => read_small(path).is_ok_and(|data| {
            let text = String::from_utf8_lossy(&data);
            text.lines().any(|line| line.trim() == "[Interface]")
        }),
        _ => false,
    }
}

/// From a file that a company or a VPN service gives out.
pub fn import(file: &Path) -> Result<(), String> {
    let end = file
        .extension()
        .map(|end| end.to_string_lossy().to_lowercase());
    let kind = match end.as_deref() {
        Some("conf") => "wireguard",
        Some("ovpn") => "openvpn",
        _ => {
            let text = t(
                "It has to be a .conf file (WireGuard) or an .ovpn file (OpenVPN)",
                "Musí to být soubor .conf (WireGuard) nebo .ovpn (OpenVPN)",
            );
            return Err(text.into());
        }
    };
    let before = read();
    let path = file.to_string_lossy();
    run(
        "nmcli",
        &["connection", "import", "type", kind, "file", &path],
    )
    .map_err(|err| match kind == "openvpn" && err.contains("plugin") {
        true => t(
            "Please install networkmanager-openvpn first",
            "Nejdříve prosím nainstalujte networkmanager-openvpn",
        )
        .into(),
        false => err,
    })?;
    // It would start at once and after every login. The user decides that.
    for vpn in read()
        .iter()
        .filter(|vpn| !before.iter().any(|old| old.id == vpn.id))
    {
        let never = [
            "connection",
            "modify",
            "uuid",
            &vpn.id,
            "connection.autoconnect",
            "no",
        ];
        run("nmcli", &never)?;
        let _ = run("nmcli", &["connection", "down", "uuid", &vpn.id]);
    }
    Ok(())
}

pub fn remove(id: &str) -> Result<(), String> {
    run("nmcli", &["connection", "delete", "uuid", id])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vpn_files_are_offered() {
        let folder = std::env::temp_dir().join(format!("vpn-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = |name: &str, text: &str| {
            std::fs::write(folder.join(name), text).unwrap();
            is_vpn(&folder.join(name))
        };
        assert!(file("work.conf", "# mine\n[Interface]\nPrivateKey = x"));
        assert!(file("home.ovpn", "client"));
        assert!(!file("nginx.conf", "server {}") && !file("notes.txt", "[Interface]"));
        assert_eq!(newest(&folder, 4, is_vpn).len(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_vpns_are_listed() {
        let list = "1:802-11-wireless:yes:Home\n2:wireguard:yes:Work\\: Prague\n3:vpn:no:Uni\n";
        let found = parse(list);
        let short: Vec<_> = (found.iter())
            .map(|vpn| (vpn.id.as_str(), vpn.name.as_str(), vpn.on))
            .collect();
        assert_eq!(short, [("2", "Work: Prague", true), ("3", "Uni", false)]);
        assert!(import(Path::new("/tmp/a.txt")).is_err());
    }
}
