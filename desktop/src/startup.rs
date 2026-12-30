// SPDX-License-Identifier: GPL-3.0-only

//! Apps that start by themselves after logging in. All desktops keep them in the
//! same folders. Starting them is done by systemd, see
//! `session/rusty-desktop.target`.

use std::{
    collections::BTreeSet,
    env, fs, io,
    path::{Path, PathBuf},
};

use crate::{
    apps::{self, App},
    config::{config_home, write},
    ini,
    lang::is_czech,
    system,
};

const SECTION: &str = "Desktop Entry";
/// How our desktop calls itself, see `session/rusty-desktop`.
const OURS: [&str; 2] = ["rusty-desktop", "COSMIC"];

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The name of its file.
    pub file: String,
    pub name: String,
    pub icon: String,
    pub command: String,
    pub on: bool,
    /// It came with an app that was installed for everybody. It can be turned
    /// off, but not removed.
    pub is_system: bool,
}

fn own() -> PathBuf {
    config_home().join("autostart")
}

fn shared() -> Vec<PathBuf> {
    let folders = env::var("XDG_CONFIG_DIRS").unwrap_or_default();
    let folders = match folders.is_empty() {
        true => "/etc/xdg",
        false => &folders,
    };
    let folders = folders.split(':').map(PathBuf::from);
    folders.map(|folder| folder.join("autostart")).collect()
}

pub fn read() -> Vec<Entry> {
    read_from(&own(), &shared())
}

fn read_from(own: &Path, shared: &[PathBuf]) -> Vec<Entry> {
    let folders = || std::iter::once(own).chain(shared.iter().map(PathBuf::as_path));
    let names: BTreeSet<String> = folders()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|file| file.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".desktop"))
        .collect();
    let mut entries: Vec<Entry> = (names.into_iter())
        .filter_map(|name| {
            let text = folders().find_map(|folder| fs::read_to_string(folder.join(&name)).ok())?;
            let is_system = shared.iter().any(|folder| folder.join(&name).is_file());
            parse(name, &text, is_system)
        })
        .collect();
    entries.sort_by_cached_key(|entry| entry.name.to_lowercase());
    entries
}

/// `None` if it is made for other desktops.
fn parse(file: String, text: &str, is_system: bool) -> Option<Entry> {
    let get = |key: &str| ini::get(text, SECTION, key);
    let ours = |list: &str| list.split(';').any(|name| OURS.contains(&name.trim()));
    if get("OnlyShowIn").is_some_and(|list| !ours(list)) || get("NotShowIn").is_some_and(ours) {
        return None;
    }
    let czech = get("Name[cs]").filter(|_| is_czech());
    let name = czech.or(get("Name")).unwrap_or(&file).to_string();
    let off = |key: &str, value: &str| get(key).is_some_and(|other| other == value);
    Some(Entry {
        name,
        icon: get("Icon").unwrap_or_default().into(),
        command: get("Exec").unwrap_or_default().into(),
        on: !off("Hidden", "true") && !off("X-GNOME-Autostart-enabled", "false"),
        is_system,
        file,
    })
}

/// Turns it on or off. A file of the system stays as it is, the user gets a
/// copy of it.
pub fn switch(entry: &Entry, on: bool) -> io::Result<()> {
    let mine = own().join(&entry.file);
    let folders = std::iter::once(own()).chain(shared());
    let text = folders
        .map(|folder| folder.join(&entry.file))
        .find_map(|file| fs::read_to_string(file).ok())
        .ok_or(io::ErrorKind::NotFound)?;
    write(&mine, &switched(&text, on))?;
    tell_systemd();
    Ok(())
}

fn switched(text: &str, on: bool) -> String {
    let text = ini::set(text, SECTION, "X-GNOME-Autostart-enabled", None);
    ini::set(&text, SECTION, "Hidden", (!on).then_some("true"))
}

pub fn remove(entry: &Entry) -> io::Result<()> {
    fs::remove_file(own().join(&entry.file))?;
    tell_systemd();
    Ok(())
}

pub fn add(app: &App) -> io::Result<()> {
    let file = apps::file(&app.id).ok_or(io::ErrorKind::NotFound)?;
    let text = fs::read_to_string(file)?;
    let name = format!("{}.desktop", app.id);
    write(&own().join(name), &switched(&text, true))?;
    tell_systemd();
    Ok(())
}

/// It makes its list of these apps when it is told to.
fn tell_systemd() {
    if env::var_os("DESKTOP_TEST").is_some() {
        return;
    }
    std::thread::spawn(|| {
        if let Err(err) = system::run("systemctl", &["--user", "daemon-reload"]) {
            eprintln!("The changed list of apps counts after the next restart: {err}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_files_replace_those_of_the_system() {
        let folder = env::temp_dir().join(format!("startup-{}", std::process::id()));
        let (own, shared) = (folder.join("own"), folder.join("shared"));
        for (place, name, text) in [
            (&shared, "b", "Name=Bee\nExec=bee"),
            (&shared, "k", "Name=Kde\nExec=k\nOnlyShowIn=KDE;"),
            (
                &shared,
                "c",
                "Name=Cosmic\nExec=c\nOnlyShowIn=GNOME;COSMIC;",
            ),
            (&shared, "n", "Name=Not\nExec=n\nNotShowIn=rusty-desktop;"),
            (&own, "b", "Name=Bee\nExec=bee\nHidden=true"),
            (&own, "a", "Name=Ape\nExec=ape --quiet"),
        ] {
            let file = place.join(format!("{name}.desktop"));
            write(&file, &format!("[Desktop Entry]\n{text}\n")).unwrap();
        }
        let found = read_from(&own, &[shared]);
        let short: Vec<_> = (found.iter())
            .map(|entry| (entry.name.as_str(), entry.on, entry.is_system))
            .collect();
        let expected = [
            ("Ape", true, false),
            ("Bee", false, true),
            ("Cosmic", true, true),
        ];
        assert_eq!(short, expected);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn off_and_on_again() {
        let text = "[Desktop Entry]\nName=a\nX-GNOME-Autostart-enabled=false\n";
        let on = |text: &str| parse("a.desktop".into(), text, false).unwrap().on;
        assert!(!on(text));
        let now = switched(text, true);
        assert!(on(&now));
        assert!(!on(&switched(&now, false)));
    }
}
