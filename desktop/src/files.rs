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
    pub fn new(path: PathBuf) -> Self {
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

/// The files in a folder that fit, the newest first.
pub fn newest(folder: &Path, most: usize, fits: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<_> = files
        .map(|file| file.path())
        .filter(|path| path.is_file() && fits(path))
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .collect();
    files.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    files.into_iter().map(|(_, path)| path).take(most).collect()
}

/// Like `fs::read`, but only for normal files of a sensible size. A pack from the
/// internet can have a link to something like /dev/zero, which never ends.
pub fn read_small(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind, Read};
    const MOST: u64 = 32 * 1024 * 1024;
    // This follows links, so links to normal files are fine.
    if !path.metadata()?.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take(MOST + 1)
        .read_to_end(&mut data)?;
    match data.len() as u64 > MOST {
        true => Err(Error::from(ErrorKind::FileTooLarge)),
        false => Ok(data),
    }
}

pub fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into()
}

/// Where the files of the desktop are.
pub fn desktop_folder() -> PathBuf {
    user_folder("DESKTOP", "Desktop")
}

pub fn pictures_folder() -> PathBuf {
    user_folder("PICTURES", "Pictures")
}

/// The user can choose these folders, but they aren't called the same in every
/// language anyway.
pub fn user_folder(kind: &str, usual_name: &str) -> PathBuf {
    let home = env::home_dir().unwrap_or_default();
    let text = fs::read_to_string(config_home().join("user-dirs.dirs")).unwrap_or_default();
    chosen_folder(&text, &home, kind).unwrap_or_else(|| home.join(usual_name))
}

fn chosen_folder(text: &str, home: &Path, kind: &str) -> Option<PathBuf> {
    let name = format!("XDG_{kind}_DIR=");
    let line = (text.lines()).find_map(|line| line.trim().strip_prefix(&name))?;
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

pub fn open_folder(folder: &Path, modules: &Modules) {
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
pub fn open_file(path: PathBuf) {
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

/// Something that can be taken back with Ctrl+Z.
#[derive(Clone, Debug, PartialEq)]
pub enum Undo {
    /// Where it was, and where it is now.
    Moved(PathBuf, PathBuf),
    /// The same for the trash, which also has a note about it.
    Trashed(PathBuf, PathBuf),
    /// It didn't exist before. Undoing this puts it into the trash.
    Created(PathBuf),
}

impl Undo {
    pub fn run(&self) -> io::Result<()> {
        match self {
            Undo::Moved(from, to) => move_or_copy(to, from),
            Undo::Trashed(from, to) => {
                move_or_copy(to, from)?;
                let mut note = to.file_name().unwrap_or_default().to_owned();
                note.push(".trashinfo");
                let trash = to.parent().and_then(Path::parent);
                if let Some(trash) = trash {
                    let _ = fs::remove_file(trash.join("info").join(note));
                }
                Ok(())
            }
            Undo::Created(path) => move_to_trash(path).map(|_| ()),
        }
    }
}

/// Also to another disk, where the files have to be copied.
fn move_or_copy(from: &Path, to: &Path) -> io::Result<()> {
    match move_to(from, to) {
        Err(err) if err.kind() == io::ErrorKind::CrossesDevices => {
            if to.symlink_metadata().is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            copy_all(from, to)?;
            remove(from)
        }
        result => result,
    }
}

/// A file, or a folder with everything in it. Links stay links.
fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)
    } else if kind.is_dir() {
        // Read before: the copy could be inside of the folder.
        let entries: Vec<_> = fs::read_dir(from)?.collect::<Result<_, _>>()?;
        fs::create_dir(to)?;
        for entry in entries {
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
        fs::set_permissions(to, from.metadata()?.permissions())
    } else if kind.is_file() {
        fs::copy(from, to).map(|_| ())
    } else {
        let text = t(
            "This kind of file can't be copied",
            "Tento druh souboru nelze kopírovat",
        );
        Err(io::Error::new(io::ErrorKind::Unsupported, text))
    }
}

/// Deletes it for good.
pub fn remove(path: &Path) -> io::Result<()> {
    match path.symlink_metadata()?.is_dir() {
        true => fs::remove_dir_all(path),
        false => fs::remove_file(path),
    }
}

/// Copies or moves files into a folder. Copies next to the original get a new
/// name. Returns what was done, and the first problem.
pub fn paste(files: &[PathBuf], folder: &Path, cut: bool) -> (Vec<Undo>, io::Result<()>) {
    let mut done = Vec::new();
    let mut result = Ok(());
    for from in files {
        let name = from.file_name().unwrap_or_default();
        let same = from.parent() == Some(folder);
        if cut && same {
            continue;
        }
        let outcome = if folder.starts_with(from) {
            let text = t(
                "A folder can't be put into itself",
                "Složku nelze vložit do ní samotné",
            );
            Err(io::Error::new(io::ErrorKind::InvalidInput, text))
        } else if cut {
            let to = folder.join(name);
            move_or_copy(from, &to).map(|_| Undo::Moved(from.clone(), to))
        } else {
            let to = copy_name(from, folder);
            let copied = copy_all(from, &to);
            if copied.is_err() {
                // Half a copy is of no use.
                let _ = remove(&to);
            }
            copied.map(|_| Undo::Created(to))
        };
        match outcome {
            Ok(undo) => done.push(undo),
            Err(err) => result = result.and(Err(err)),
        }
    }
    (done, result)
}

/// "photo.jpg", or "photo (copy).jpg" if that exists already.
fn copy_name(from: &Path, folder: &Path) -> PathBuf {
    let name = file_name(from);
    let plain = folder.join(&name);
    if plain.symlink_metadata().is_err() {
        return plain;
    }
    let dot = name.rfind('.').filter(|dot| *dot > 0 && !from.is_dir());
    let (start, end) = name.split_at(dot.unwrap_or(name.len()));
    free_name(folder, &format!("{start} ({})", t("copy", "kopie")), end)
}

/// Moves it to the trash, where file managers can bring it back. Returns where
/// it is then.
/// See https://specifications.freedesktop.org/trash-spec/latest
pub fn move_to_trash(path: &Path) -> io::Result<PathBuf> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .unwrap_or_else(|| env::home_dir().unwrap_or_default().join(".local/share"));
    trash(path, &data.join("Trash"))
}

fn trash(path: &Path, trash: &Path) -> io::Result<PathBuf> {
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
        let to = files.join(name);
        let result = match created {
            Ok(mut file) => file
                .write_all(text.as_bytes())
                .and_then(|_| move_or_copy(path, &to)),
            // Another file with this name is in there already.
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };
        match result {
            Ok(()) => return Ok(to),
            Err(err) => {
                let _ = fs::remove_file(info);
                if err.kind() != io::ErrorKind::AlreadyExists {
                    return Err(err);
                }
            }
        }
    }
    unreachable!("there is always another number")
}

/// Like in the address of a website: "%20" for a space.
pub fn escaped(path: &Path) -> String {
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

pub fn unescaped(text: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let bytes = text.as_bytes();
    let mut path = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let code = (bytes[index] == b'%')
            .then(|| text.get(index + 1..index + 3))
            .flatten()
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        path.push(code.unwrap_or(bytes[index]));
        index += if code.is_some() { 3 } else { 1 };
    }
    PathBuf::from(std::ffi::OsString::from_vec(path))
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

/// For what isn't a setting: nobody wants to edit that by hand.
pub fn state_folder() -> PathBuf {
    env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
        .unwrap_or_else(|| env::home_dir().unwrap_or_default().join(".local/state"))
        .join("desktop")
}

fn places_file() -> PathBuf {
    state_folder().join("icons.json")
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
        let find = |text| chosen_folder(text, home, "DESKTOP");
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
    fn copying_and_undoing() {
        let folder = test_folder("paste");
        let (from, to) = (folder.join("from"), folder.join("to"));
        fs::create_dir_all(from.join("sub")).unwrap();
        fs::create_dir(&to).unwrap();
        fs::write(from.join("sub/a.txt"), "a").unwrap();
        std::os::unix::fs::symlink("nowhere", from.join("link")).unwrap();

        let (done, result) = paste(std::slice::from_ref(&from), &to, false);
        result.unwrap();
        assert_eq!(done, [Undo::Created(to.join("from"))]);
        assert_eq!(fs::read_to_string(to.join("from/sub/a.txt")).unwrap(), "a");
        assert!(to.join("from/link").is_symlink());

        // A copy next to the original.
        let file = from.join("sub/a.txt");
        paste(std::slice::from_ref(&file), &from.join("sub"), false)
            .1
            .unwrap();
        paste(std::slice::from_ref(&file), &from.join("sub"), false)
            .1
            .unwrap();
        let word = t("copy", "kopie");
        assert!(from.join(format!("sub/a ({word}).txt")).exists());
        assert!(from.join(format!("sub/a ({word}) 2.txt")).exists());

        // Moving, and back again.
        let (done, result) = paste(std::slice::from_ref(&file), &to, true);
        result.unwrap();
        assert!(!file.exists() && to.join("a.txt").exists());
        done[0].run().unwrap();
        assert!(file.exists() && !to.join("a.txt").exists());

        // Never into itself, and nothing is replaced.
        assert!(
            paste(std::slice::from_ref(&from), &from.join("sub"), false)
                .1
                .is_err()
        );
        assert!(paste(std::slice::from_ref(&from), &to, true).1.is_err());
        assert!(from.join("sub/a.txt").exists());

        // Out of the trash.
        let can = folder.join("Trash");
        let trashed = trash(&file, &can).unwrap();
        Undo::Trashed(file.clone(), trashed).run().unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "a");
        assert_eq!(fs::read_dir(can.join("info")).unwrap().count(), 0);
        assert_eq!(
            unescaped(&escaped(Path::new("/a b/%ž"))),
            Path::new("/a b/%ž")
        );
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
