// SPDX-License-Identifier: GPL-3.0-only

//! The files and folders on the desktop: finds them, and opens, renames, moves
//! and deletes them.

use std::{
    collections::HashMap,
    env,
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::LazyLock,
    thread,
    time::{Duration, Instant},
};

use chrono::Local;
use rustix::{
    fs::{CWD, RenameFlags, renameat_with},
    io::Errno,
};

use crate::{
    apps::{self, App, start_command_in},
    config::{self, Modules, config_home},
    lang::t,
    modules::Module,
    system::notifications,
};

/// A file or folder on the desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// What is written below its icon.
    pub name: String,
    pub is_folder: bool,
    /// It starts this app.
    pub app: Option<App>,
    /// Names of icons that fit, the best one first.
    pub icons: Vec<String>,
}

impl Entry {
    fn new(path: PathBuf) -> Self {
        let name = file_name(&path);
        let is_folder = path.is_dir();
        let app = match path.extension().is_some_and(|end| end == "desktop") {
            true => apps::shortcut(&path),
            false => None,
        };
        let icons = match is_folder {
            true => vec!["folder".into()],
            false => file_icons(&name),
        };
        Entry {
            name: app.as_ref().map_or(name, |app| app.name.clone()),
            path,
            is_folder,
            app,
            icons,
        }
    }

    pub fn open(&self, modules: &Modules) {
        if let Some(app) = &self.app {
            app.start();
        } else if self.is_folder {
            open_folder(&self.path, modules);
        } else {
            open_file(self.path.clone());
        }
    }
}

pub fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into()
}

/// Where the files of the desktop are. The user can choose that, but it isn't
/// called the same in every language anyway.
pub fn desktop_folder() -> PathBuf {
    let home = env::home_dir().unwrap_or_default();
    let text = fs::read_to_string(config_home().join("user-dirs.dirs")).unwrap_or_default();
    chosen_folder(&text, &home).unwrap_or_else(|| home.join("Desktop"))
}

fn chosen_folder(text: &str, home: &Path) -> Option<PathBuf> {
    let line = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("XDG_DESKTOP_DIR="))?;
    let value = line.trim_matches('"').trim_end_matches('/');
    let folder = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    // The home folder itself means that there is none.
    (folder.is_absolute() && folder != home).then_some(folder)
}

/// Folders come first, then everything by its name.
pub fn list(folder: &Path) -> Vec<Entry> {
    let Ok(files) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = files
        .flatten()
        .filter(|file| {
            let name = file.file_name();
            let name = name.to_string_lossy();
            // Hidden files, and copies that editors leave behind.
            !name.starts_with('.') && !name.ends_with('~')
        })
        .map(|file| Entry::new(file.path()))
        .collect();
    entries.sort_by_cached_key(|entry| (!entry.is_folder, entry.name.to_lowercase()));
    entries
}

// Icons

/// What kind of file it is by the end of its name, such as "txt": "text/plain".
/// A database that every Linux desktop has lists them.
static KINDS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let text = fs::read_to_string("/usr/share/mime/globs2").unwrap_or_default();
    read_kinds(&text)
});

/// A more general icon for some kinds of files.
static GENERAL_ICONS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let text = fs::read_to_string("/usr/share/mime/generic-icons").unwrap_or_default();
    let lines = text.lines().filter_map(|line| line.split_once(':'));
    lines
        .map(|(kind, icon)| (kind.into(), icon.into()))
        .collect()
});

fn read_kinds(text: &str) -> HashMap<String, String> {
    let mut kinds = HashMap::new();
    // Every line is like "50:text/plain:*.txt", the most important ones first.
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let mut parts = line.split(':').skip(1);
        if let (Some(kind), Some(pattern)) = (parts.next(), parts.next())
            && let Some(end) = pattern.strip_prefix("*.")
        {
            let end = end.to_lowercase();
            kinds.entry(end).or_insert_with(|| kind.to_string());
        }
    }
    kinds
}

fn file_icons(name: &str) -> Vec<String> {
    let name = name.to_lowercase();
    // For "a.tar.gz", look for "tar.gz" before "gz".
    let ends = name.match_indices('.').map(|(dot, _)| &name[dot + 1..]);
    let mut icons = Vec::new();
    if let Some(kind) = ends.filter_map(|end| KINDS.get(end)).next() {
        icons.push(kind.replace('/', "-"));
        icons.extend(GENERAL_ICONS.get(kind).cloned());
        let group = kind.split('/').next().unwrap_or_default();
        icons.push(format!("{group}-x-generic"));
    }
    icons.push("text-x-generic".into());
    icons
}

// What can be done with them

/// Tells the user about a problem.
pub fn complain(text: String) {
    eprintln!("{text}");
    thread::spawn(move || {
        if let Err(err) = notifications::send(t("Desktop", "Plocha"), &text) {
            eprintln!("Couldn't show a notification: {err}");
        }
    });
}

fn open_folder(folder: &Path, modules: &Modules) {
    if let Some(command) = Module::Files.command(modules) {
        // The folder is not a part of the command, so its name can be anything.
        let command = format!("{command} \"$0\"");
        let folder = folder.to_string_lossy();
        return apps::start_command(&["sh", "-c", &command, &folder].map(String::from));
    }
    open_terminal(folder, modules);
    let names: Vec<_> = (Module::Files.known().iter())
        .map(|known| known.name)
        .collect();
    complain(format!(
        "{} {}",
        t(
            "No file manager is installed, so the folder opens in the terminal. These work:",
            "Není nainstalovaný správce souborů, složka se proto otevře v terminálu. Fungují:",
        ),
        names.join(", ")
    ));
}

pub fn open_terminal(folder: &Path, modules: &Modules) {
    if let Some(command) = Module::Terminal.command(modules) {
        let parts = ["sh", "-c", &command].map(String::from);
        start_command_in(&parts, Some(folder.into()));
    }
}

/// The app that is set for such files.
fn app_for(path: &Path) -> Option<App> {
    let ask = |arguments: &[&OsStr]| {
        let mut command = Command::new("xdg-mime");
        command.arg("query").args(arguments).stderr(Stdio::null());
        let output = command.output().ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        Some(text.trim().to_string()).filter(|text| !text.is_empty())
    };
    // One that isn't trusted can be read, but should never start anything.
    let kind = match path.extension().is_some_and(|end| end == "desktop") {
        true => "text/plain".into(),
        false => ask(&["filetype".as_ref(), path.as_ref()])?,
    };
    let app = ask(&["default".as_ref(), kind.as_ref()])?;
    let app = apps::find(app.trim_end_matches(".desktop"))?;
    (!app.command.is_empty()).then_some(app)
}

/// Opens it in the app that is set for such files.
fn open_file(path: PathBuf) {
    thread::spawn(move || {
        // "xdg-open" doesn't know our terminal, which editors like vim need.
        if let Some(app) = app_for(&path) {
            return app.start_with(&[&path.to_string_lossy()]);
        }
        if path.extension().is_some_and(|end| end == "desktop") {
            return;
        }
        let started = Instant::now();
        let result = Command::new("setsid")
            .args(["--wait", "--", "xdg-open"])
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status();
        let failed = !result.is_ok_and(|status| status.success());
        // It ends together with the app. Later on, something else went wrong.
        if failed && started.elapsed() < Duration::from_secs(3) {
            let text = t("No app can open this:", "Žádná aplikace neumí otevřít:");
            complain(format!("{text} {}", file_name(&path)));
        }
    });
}

/// A name that isn't used yet: "New folder", "New folder 2" and so on.
fn free_name(folder: &Path, name: &str, end: &str) -> PathBuf {
    let names = (1..).map(|number| match number {
        1 => folder.join(format!("{name}{end}")),
        _ => folder.join(format!("{name} {number}{end}")),
    });
    let mut free = names.filter(|path| path.symlink_metadata().is_err());
    free.next().expect("there is always another number")
}

pub fn new_folder(folder: &Path) -> io::Result<PathBuf> {
    let path = free_name(folder, t("New folder", "Nová složka"), "");
    fs::create_dir_all(folder)?;
    fs::create_dir(&path)?;
    Ok(path)
}

pub fn new_file(folder: &Path) -> io::Result<PathBuf> {
    let path = free_name(folder, t("New file", "Nový soubor"), ".txt");
    fs::create_dir_all(folder)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    Ok(path)
}

/// Never replaces another file.
fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some disks can't check that themselves.
        Err(Errno::INVAL | Errno::NOSYS) if to.symlink_metadata().is_err() => fs::rename(from, to),
        result => Ok(result?),
    }
}

pub fn rename(path: &Path, name: &str) -> io::Result<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name.starts_with('.') {
        let text = t(
            "A name can't be empty, contain \"/\" or start with a dot",
            "Název nesmí být prázdný, obsahovat „/“ ani začínat tečkou",
        );
        return Err(io::Error::new(io::ErrorKind::InvalidInput, text));
    }
    let new = path.with_file_name(name);
    if new != path {
        move_to(path, &new)?;
    }
    Ok(new)
}

pub fn move_into(path: &Path, folder: &Path) -> io::Result<()> {
    move_to(path, &folder.join(path.file_name().unwrap_or_default()))
}

/// Moves it to the trash, where file managers can bring it back.
/// See https://specifications.freedesktop.org/trash-spec/latest
pub fn move_to_trash(path: &Path) -> io::Result<()> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .unwrap_or_else(|| env::home_dir().unwrap_or_default().join(".local/share"));
    trash(path, &data.join("Trash"))
}

fn trash(path: &Path, trash: &Path) -> io::Result<()> {
    let (files, infos) = (trash.join("files"), trash.join("info"));
    fs::create_dir_all(&files)?;
    fs::create_dir_all(&infos)?;
    let text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        escaped(path),
        Local::now().format("%Y-%m-%dT%H:%M:%S")
    );
    let name = file_name(path);
    for number in 1.. {
        let name = match number {
            1 => name.clone(),
            _ => format!("{name}.{number}"),
        };
        let info = infos.join(format!("{name}.trashinfo"));
        let created = OpenOptions::new().write(true).create_new(true).open(&info);
        let result = match created {
            Ok(mut file) => file
                .write_all(text.as_bytes())
                .and_then(|_| move_to(path, &files.join(name))),
            // Another file with this name is in there already.
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };
        match result {
            Ok(()) => return Ok(()),
            Err(err) => {
                let _ = fs::remove_file(info);
                if err.kind() != io::ErrorKind::AlreadyExists {
                    return Err(err);
                }
            }
        }
    }
    Ok(())
}

/// Like in the address of a website: "%20" for a space.
fn escaped(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut text = String::new();
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                text.push(*byte as char);
            }
            _ => text.push_str(&format!("%{byte:02X}")),
        }
    }
    text
}

// Places on the screen

/// The column and the row of an icon.
pub type Place = (usize, usize);
/// Where the user put the icons, by the name of the file.
pub type Places = HashMap<String, Place>;

/// Everything the user didn't put somewhere fills the free places, column by
/// column from the top left.
pub fn arrange(names: &[String], places: &Places, (columns, rows): Place) -> Vec<Place> {
    let mut used = Vec::new();
    let mut result: Vec<Option<Place>> = Vec::new();
    for name in names {
        let place = (places.get(name).copied())
            // The screen may be smaller now.
            .filter(|place| place.0 < columns && place.1 < rows && !used.contains(place));
        used.extend(place);
        result.push(place);
    }
    let mut free = (0..)
        .map(|index| (index / rows.max(1), index % rows.max(1)))
        .filter(|place| !used.contains(place));
    (result.into_iter())
        .map(|place| place.or_else(|| free.next()).unwrap_or_default())
        .collect()
}

/// Not a part of the settings: nobody wants to edit that by hand.
fn places_file() -> PathBuf {
    let folder = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .unwrap_or_else(|| env::home_dir().unwrap_or_default().join(".local/state"));
    folder.join("desktop/icons.json")
}

pub fn load_places() -> Places {
    let text = fs::read_to_string(places_file()).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_places(places: &Places) {
    let result = serde_json::to_string(places)
        .map_err(io::Error::other)
        .and_then(|text| config::write(&places_file(), &text));
    if let Err(err) = result {
        eprintln!("Couldn't save where the icons are: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("files-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn folder_of_the_desktop() {
        let home = Path::new("/home/me");
        let find = |text| chosen_folder(text, home);
        assert_eq!(
            find("# a\nXDG_DESKTOP_DIR=\"$HOME/Plocha\"\n"),
            Some("/home/me/Plocha".into())
        );
        assert_eq!(find("XDG_DESKTOP_DIR=\"/data/d\""), Some("/data/d".into()));
        assert_eq!(find("XDG_DESKTOP_DIR=\"$HOME/\""), None);
        assert_eq!(find("XDG_MUSIC_DIR=\"$HOME/Music\""), None);
    }

    #[test]
    fn icons_fill_the_columns() {
        let names = ["a", "b", "c", "d"].map(String::from);
        let grid = (3, 2);
        let none = Places::new();
        assert_eq!(
            arrange(&names, &none, grid),
            [(0, 0), (0, 1), (1, 0), (1, 1)]
        );
        let places = Places::from([("c".into(), (0, 0)), ("a".into(), (9, 9))]);
        assert_eq!(
            arrange(&names, &places, grid),
            [(0, 1), (1, 0), (0, 0), (1, 1)]
        );
        // Two files can't be in one place.
        let places = Places::from([("a".into(), (2, 1)), ("b".into(), (2, 1))]);
        let all = arrange(&names, &places, grid);
        assert_eq!(all[..2], [(2, 1), (0, 0)]);
        // More files than places.
        assert_eq!(arrange(&names, &none, (1, 1)).last(), Some(&(3, 0)));
        arrange(&names, &none, (0, 0));
    }

    #[test]
    fn files_are_never_replaced() {
        let folder = test_folder("rename");
        let (a, b) = (folder.join("a"), folder.join("b"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        assert!(rename(&a, "b").is_err());
        for name in ["", " ", "x/y", "..", ".x"] {
            assert!(rename(&a, name).is_err(), "{name}");
        }
        assert_eq!(rename(&a, "a").unwrap(), a);
        assert_eq!(rename(&a, " c d ").unwrap(), folder.join("c d"));
        let first = new_folder(&folder).unwrap();
        let second = new_folder(&folder).unwrap();
        assert_ne!(first, second);
        fs::write(first.join("b"), "other").unwrap();
        assert!(move_into(&b, &first).is_err());
        move_into(&b, &second).unwrap();
        assert_eq!(fs::read_to_string(first.join("b")).unwrap(), "other");
        assert_eq!(fs::read_to_string(second.join("b")).unwrap(), "b");
        // A folder can't be put into itself.
        assert!(move_into(&first, &first).is_err());
        fs::write(folder.join(".hidden"), "").unwrap();
        let names: Vec<_> = list(&folder).into_iter().map(|entry| entry.name).collect();
        assert_eq!(names, [file_name(&first), file_name(&second), "c d".into()]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn trash_keeps_everything() {
        let folder = test_folder("trash");
        let can = folder.join("Trash");
        let file = folder.join("ž a.txt");
        for text in ["one", "two"] {
            fs::write(&file, text).unwrap();
            trash(&file, &can).unwrap();
            assert!(!file.exists());
        }
        let read = |path: &str| fs::read_to_string(can.join(path)).unwrap();
        assert_eq!(read("files/ž a.txt"), "one");
        assert_eq!(read("files/ž a.txt.2"), "two");
        assert!(read("info/ž a.txt.2.trashinfo").contains("/%C5%BE%20a.txt\nDeletionDate=2"));
        assert!(trash(&folder.join("missing"), &can).is_err());
        assert_eq!(fs::read_dir(can.join("info")).unwrap().count(), 2);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn kinds_of_files() {
        let kinds = read_kinds("# x\n80:text/html:*.html\n50:text/plain:*.TXT\n40:other/x:*.txt\n");
        assert_eq!(kinds["txt"], "text/plain");
        assert_eq!(kinds.len(), 2);
        assert_eq!(file_icons("no end"), ["text-x-generic"]);
    }
}
