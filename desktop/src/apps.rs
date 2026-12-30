// SPDX-License-Identifier: GPL-3.0-only

//! Finds installed apps and starts them.
//!
//! An installed app is described by a ".desktop" file: its name, its icon and
//! the command that starts it.

use std::{
    collections::HashSet,
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::{lang::is_czech, modules};

/// The Settings app belongs to the desktop, so it has no ".desktop" file.
pub const SETTINGS_ID: &str = "desktop-settings";

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    /// The name of its file, without ".desktop".
    pub id: String,
    pub name: String,
    /// An icon name, or the full path of a picture.
    pub icon: String,
    /// The command that starts it. Empty if we don't know it.
    pub command: Vec<String>,
    /// It runs inside a terminal, such as htop.
    pub in_terminal: bool,
    /// The types of files that it opens, like "text/plain".
    pub kinds: Vec<String>,
    /// How its windows call themselves, if that isn't the `id`.
    window_class: String,
    /// Other words to find it by.
    keywords: String,
    /// It should be in the list of all apps.
    visible: bool,
}

impl App {
    /// For a window whose app isn't installed in the usual way.
    pub fn unknown(app_id: &str) -> Self {
        App {
            id: app_id.into(),
            name: app_id.into(),
            icon: app_id.into(),
            command: Vec::new(),
            in_terminal: false,
            kinds: Vec::new(),
            window_class: String::new(),
            keywords: String::new(),
            visible: false,
        }
    }

    fn settings() -> Self {
        // It is installed next to the taskbar.
        let program = env::current_exe()
            .map(|path| path.with_file_name(SETTINGS_ID))
            .unwrap_or_else(|_| SETTINGS_ID.into());
        App {
            id: SETTINGS_ID.into(),
            name: crate::lang::t("Settings", "Nastavení").into(),
            icon: String::new(),
            command: vec![program.to_string_lossy().into()],
            in_terminal: false,
            kinds: Vec::new(),
            window_class: String::new(),
            keywords: "settings nastavení wallpaper tapeta wifi sound zvuk".into(),
            visible: true,
        }
    }

    pub fn start(&self) {
        self.start_with(&[]);
    }

    pub fn start_with(&self, more: &[&str]) {
        if self.command.is_empty() {
            eprintln!("Don't know how to start {}", self.id);
            return;
        }
        let mut command = match self.in_terminal {
            true => modules::in_terminal(),
            false => Vec::new(),
        };
        command.extend(self.command.iter().cloned());
        command.extend(more.iter().map(|part| part.to_string()));
        start_command(&command);
    }
}

/// Runs a program that has nothing more to do with this one.
pub fn start_command(parts: &[String]) {
    start_command_in(parts, env::home_dir());
}

pub fn start_command_in(parts: &[String], folder: Option<PathBuf>) {
    // "setsid --fork" detaches the app, so it keeps running without the taskbar.
    let mut command = Command::new("setsid");
    command
        .args(["--fork", "--"])
        .args(parts)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
        command.current_dir(folder);
    }
    if let Err(err) = command.status() {
        eprintln!("Couldn't start {}: {err}", parts.join(" "));
    }
}

/// The app that a window belongs to, or a pinned app.
pub fn find(app_id: &str) -> Option<App> {
    if app_id == SETTINGS_ID {
        return Some(App::settings());
    }
    find_in(&folders(), app_id)
}

/// Whether a ".desktop" file is one of an installed app, or a link to one.
pub fn is_installed(path: &Path) -> bool {
    let Ok(real) = path.canonicalize() else {
        return false;
    };
    folders().iter().any(|folder| {
        let folder = folder.canonicalize();
        folder.is_ok_and(|folder| real.starts_with(folder))
    }) || path.file_stem().is_some_and(|name| name == SETTINGS_ID)
}

/// The app that a ".desktop" file on the desktop starts. Any file could call
/// itself "Firefox", so it has to belong to an installed app, or someone made it
/// executable on purpose.
pub fn shortcut(path: &Path) -> Option<App> {
    let real = path.canonicalize().ok()?;
    let installed = is_installed(path);
    let executable = real.metadata().ok()?.permissions().mode() & 0o111 != 0;
    if !installed && !executable {
        return None;
    }
    if path.file_stem()? == SETTINGS_ID {
        return Some(App::settings());
    }
    read(path).filter(|app| !app.command.is_empty())
}

/// Puts an app on the desktop. The file is only a link, so an update of the app
/// also counts for it.
pub fn create_shortcut(app: &App, folder: &Path) -> io::Result<()> {
    let name = format!("{}.desktop", app.id);
    let link = folder.join(&name);
    let file = (folders().into_iter())
        .map(|folder| folder.join(&name))
        .find(|file| file.is_file());
    if let Some(file) = file {
        return symlink(file, link);
    }
    let quoted: Vec<_> = (app.command.iter())
        .map(|part| format!("\"{part}\""))
        .collect();
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={}\nIcon={}\nExec={}\n",
        app.name,
        app.icon,
        quoted.join(" "),
    );
    let mut options = OpenOptions::new();
    let mut file = options
        .write(true)
        .create_new(true)
        .mode(0o755)
        .open(link)?;
    file.write_all(text.as_bytes())
}

/// Every app for the Start menu, sorted by name.
pub fn all() -> Vec<App> {
    let mut apps = all_in(&folders());
    apps.push(App::settings());
    apps.sort_by_cached_key(|app| app.name.to_lowercase());
    apps
}

fn all_in(folders: &[PathBuf]) -> Vec<App> {
    // An app of the user replaces the one of the system with the same name.
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for folder in folders {
        let Ok(files) = fs::read_dir(folder) else {
            continue;
        };
        for file in files.flatten() {
            if seen.insert(file.file_name())
                && let Some(app) = read(&file.path())
                && app.visible
            {
                apps.push(app);
            }
        }
    }
    apps
}

/// The apps that fit to what was typed, the best ones first.
pub fn search<'a>(apps: &'a [App], text: &str) -> Vec<&'a App> {
    let text = text.trim().to_lowercase();
    let score = |app: &App| {
        let name = app.name.to_lowercase();
        if name.starts_with(&text) {
            Some(0)
        } else if name.split_whitespace().any(|word| word.starts_with(&text)) {
            Some(1)
        } else if name.contains(&text) {
            Some(2)
        } else if app.id.to_lowercase().contains(&text) || app.keywords.contains(&text) {
            Some(3)
        } else {
            None
        }
    };
    let mut found: Vec<_> = apps
        .iter()
        .filter_map(|app| Some((score(app)?, app)))
        .collect();
    found.sort_by_key(|(score, _)| *score);
    found.into_iter().map(|(_, app)| app).collect()
}

fn find_in(folders: &[PathBuf], app_id: &str) -> Option<App> {
    if app_id.is_empty() || app_id.contains('/') {
        return None;
    }
    // Usually the file is named after the app.
    if let Some(app) = folders
        .iter()
        .find_map(|folder| read(&folder.join(format!("{app_id}.desktop"))))
    {
        return Some(app);
    }
    // Otherwise look through all of them.
    let apps: Vec<App> = folders
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flatten()
        .filter_map(|file| read(&file.ok()?.path()))
        .collect();
    apps.iter()
        .find(|app| app.window_class.eq_ignore_ascii_case(app_id))
        .or_else(|| apps.iter().find(|app| app.id.eq_ignore_ascii_case(app_id)))
        .cloned()
}

/// Its ".desktop" file.
pub fn file(id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains('/') {
        return None;
    }
    let files = (folders().into_iter()).map(|folder| folder.join(format!("{id}.desktop")));
    files.into_iter().find(|file| file.is_file())
}

fn folders() -> Vec<PathBuf> {
    let user = env::var_os("XDG_DATA_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(env::home_dir()?.join(".local/share")));
    let system = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|paths| !paths.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    user.into_iter()
        .chain(system.split(':').map(PathBuf::from))
        .map(|folder| folder.join("applications"))
        .collect()
}

fn read(path: &Path) -> Option<App> {
    if path.extension()? != "desktop" {
        return None;
    }
    parse(path.file_stem()?.to_str()?, &fs::read_to_string(path).ok()?)
}

fn parse(id: &str, text: &str) -> Option<App> {
    let mut app = App::unknown(id);
    app.icon.clear();
    app.visible = true;
    let mut czech_name = None;
    let entry = text
        .lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['));
    for line in entry {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "Name" => app.name = value.into(),
            "Name[cs]" => czech_name = Some(value.to_string()),
            "Keywords" | "Keywords[cs]" | "GenericName" | "GenericName[cs]" => {
                app.keywords.push_str(&value.to_lowercase());
                app.keywords.push(' ');
            }
            "NoDisplay" if value == "true" => app.visible = false,
            "Type" if value != "Application" => app.visible = false,
            // Parts of another desktop, such as the settings of KDE.
            "OnlyShowIn" => app.visible = false,
            "Icon" => app.icon = value.into(),
            "Exec" => app.command = parse_command(value),
            "MimeType" => app.kinds = value.split_terminator(';').map(str::to_string).collect(),
            "StartupWMClass" => app.window_class = value.into(),
            "Terminal" => app.in_terminal = value == "true",
            // The way for a user to remove an app of the system.
            "Hidden" if value == "true" => return None,
            _ => {}
        }
    }
    if let Some(name) = czech_name.filter(|_| is_czech()) {
        app.name = name;
    }
    app.visible &= !app.command.is_empty();
    Some(app)
}

/// Splits a command into its parts. Drops the places for files to open ("%U").
pub fn parse_command(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = text.chars();
    while let Some(char) = chars.next() {
        match char {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => part.extend(chars.next()),
            '%' => {
                if chars.next() == Some('%') {
                    part.push('%');
                    started = true;
                }
            }
            ' ' | '\t' if !quoted => {
                if started {
                    parts.push(std::mem::take(&mut part));
                }
                started = false;
            }
            _ => {
                part.push(char);
                started = true;
            }
        }
    }
    if started {
        parts.push(part);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(parse_command("kitty"), ["kitty"]);
        assert_eq!(parse_command("claude-desktop %U"), ["claude-desktop"]);
        assert_eq!(parse_command("a  --x=%f b"), ["a", "--x=", "b"]);
        assert_eq!(
            parse_command(r#""/opt/my app/run" "say \"hi\"" "" 100%%"#),
            ["/opt/my app/run", r#"say "hi""#, "", "100%"]
        );
    }

    #[test]
    fn only_the_main_entry_is_read() {
        let text = "# comment\n[Desktop Entry]\nName=Files\nName[cs]=Soubory\n\
                    Exec=files %U\nIcon=folder\n\n[Desktop Action new]\nName=New\nExec=files --new";
        let app = parse("org.files", text).unwrap();
        assert_eq!(app.name, "Files");
        assert_eq!(app.command, ["files"]);
        assert_eq!(app.icon, "folder");
    }

    #[test]
    fn terminal_apps_open_in_a_terminal() {
        let app = parse("htop", "[Desktop Entry]\nExec=htop\nTerminal=true").unwrap();
        assert_eq!(app.command, ["htop"]);
        assert!(app.in_terminal);
    }

    #[test]
    fn searching() {
        let app = |name: &str, keywords: &str| {
            let text = format!("[Desktop Entry]\nName={name}\nExec=x\nKeywords={keywords}");
            parse(name, &text).unwrap()
        };
        let apps = [
            app("Text Editor", ""),
            app("Terminal", ""),
            app("Contexts", ""),
            app("Kitty", "Shell;Terminal;"),
        ];
        let names = |text| -> Vec<String> {
            let found = search(&apps, text);
            found.iter().map(|app| app.name.clone()).collect()
        };
        assert_eq!(
            names("te"),
            ["Text Editor", "Terminal", "Contexts", "Kitty"]
        );
        assert_eq!(names(" EDIT"), ["Text Editor"]);
        assert_eq!(names("shell"), ["Kitty"]);
        assert!(names("xyz").is_empty());
    }

    #[test]
    fn hidden_apps_are_skipped() {
        assert_eq!(parse("a", "[Desktop Entry]\nExec=a\nHidden=true"), None);
    }

    #[test]
    fn windows_find_their_app() {
        let folder = env::temp_dir().join(format!("taskbar-test-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, text: &str| fs::write(folder.join(name), text).unwrap();
        write("files.desktop", "[Desktop Entry]\nExec=files");
        write("Code.desktop", "[Desktop Entry]\nExec=code");
        write(
            "chat.desktop",
            "[Desktop Entry]\nExec=chat\nStartupWMClass=ChatWindow",
        );
        let find = |app_id| find_in(std::slice::from_ref(&folder), app_id).map(|app| app.id);
        assert_eq!(find("files").as_deref(), Some("files"));
        assert_eq!(find("code").as_deref(), Some("Code"));
        assert_eq!(find("chatwindow").as_deref(), Some("chat"));
        assert_eq!(find("other"), None);
        assert_eq!(find(""), None);
        fs::remove_dir_all(&folder).unwrap();
    }
}
