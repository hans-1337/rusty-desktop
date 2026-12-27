// SPDX-License-Identifier: GPL-3.0-only

//! Lets other apps have their own pages in the Settings app.
//!
//! An app describes its settings in a small file. The package of the app puts it
//! into /usr/share/rusty-desktop/apps, for example `rex.toml`:
//!
//! ```toml
//! command = "rex"                 # only shown if this is installed
//! name = "rex"
//! icon = "terminal"               # one of the line icons
//! config = "rex/config.toml"      # below ~/.config
//!
//! [[pages]]
//! name = ["Personalization", "Přizpůsobení"]     # English, Czech
//!
//! [[pages.rows]]
//! kind = "slider"
//! key = "look.font_size"          # the name in the config file
//! name = ["Font size", "Velikost písma"]
//! default = 13
//! from = 6
//! to = 32
//! step = 1
//! ```
//!
//! The kinds of rows are in `Kind`. Settings writes changes into the config file
//! of the app and leaves everything else in it as it was. The app has to watch
//! the file.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use toml::{Table, Value};

use crate::{config, lang::is_czech, modules::installed};

/// The same text in English and in Czech. One for both is enough, too.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Text {
    #[default]
    None,
    One(String),
    Both(Vec<String>),
}

impl Text {
    pub fn get(&self) -> &str {
        match self {
            Text::None => "",
            Text::One(text) => text,
            Text::Both(texts) => {
                let czech = texts.get(1).filter(|_| is_czech());
                czech.or(texts.first()).map_or("", String::as_str)
            }
        }
    }

    /// In both languages, for searching.
    pub fn all(&self) -> Vec<&str> {
        match self {
            Text::None => Vec::new(),
            Text::One(text) => vec![text],
            Text::Both(texts) => texts.iter().map(String::as_str).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct AppSettings {
    pub command: String,
    pub name: String,
    #[serde(default)]
    pub icon: String,
    config: String,
    #[serde(default)]
    pub pages: Vec<Page>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Page {
    pub name: Text,
    #[serde(default)]
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Row {
    pub kind: Kind,
    /// Like "look.font_size": the part of the file, and the name in it.
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub name: Text,
    #[serde(default)]
    pub help: Text,
    /// What the app does without this setting.
    pub default: Option<Value>,
    /// For a slider.
    #[serde(default)]
    pub from: f32,
    #[serde(default)]
    pub to: f32,
    #[serde(default)]
    pub step: f32,
    /// What can be chosen, as it is in the file, and how it is called.
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub labels: Vec<Text>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Starts a new group of rows.
    Title,
    /// An explanation.
    Text,
    Switch,
    Slider,
    /// A few choices next to each other.
    Choice,
    /// Many choices, in a list that opens.
    List,
    /// Something to type in.
    Input,
    /// Like "#4cc2ff". Empty means: like the desktop.
    Color,
    /// A keyboard shortcut like "Ctrl+Shift+T".
    Keys,
}

/// The descriptions of all apps that are installed.
pub fn find() -> Vec<AppSettings> {
    let home = env::home_dir().unwrap_or_default();
    let own = env::var_os("XDG_DATA_HOME").filter(|folder| !folder.is_empty());
    let own = own.map_or_else(|| home.join(".local/share"), PathBuf::from);
    let shared = env::var("XDG_DATA_DIRS").unwrap_or_default();
    let shared = match shared.is_empty() {
        true => "/usr/local/share:/usr/share".into(),
        false => shared,
    };
    let folders = [own].into_iter().chain(env::split_paths(&shared));
    let mut apps: Vec<AppSettings> = Vec::new();
    for folder in folders {
        let files = fs::read_dir(folder.join("rusty-desktop/apps"));
        for file in files.into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_none_or(|end| end != "toml") {
                continue;
            }
            match read(&path) {
                // The first folder wins, like everywhere on Linux.
                Ok(app) if apps.iter().any(|other| other.command == app.command) => {}
                Ok(app) if installed(&app.command) => apps.push(app),
                Ok(_) => {}
                Err(err) => eprintln!("{} has a mistake: {err}", path.display()),
            }
        }
    }
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    apps
}

fn read(path: &Path) -> Result<AppSettings, String> {
    let text = fs::read_to_string(path).map_err(|err| err.to_string())?;
    let app: AppSettings = toml::from_str(&text).map_err(|err| err.to_string())?;
    // Nothing outside of ~/.config may be changed.
    let config = Path::new(&app.config);
    let inside = |part| matches!(part, std::path::Component::Normal(_));
    if app.config.is_empty() || !config.components().all(inside) {
        return Err("\"config\" has to be a path below ~/.config".into());
    }
    Ok(app)
}

/// The config file of an app. Changes single settings, the others stay.
pub struct ConfigFile {
    path: PathBuf,
    /// `None` if there is a mistake in it. Then it is better not to touch it.
    table: Option<Table>,
}

impl ConfigFile {
    pub fn open(app: &AppSettings) -> Self {
        Self::at(config::config_home().join(&app.config))
    }

    pub fn at(path: PathBuf) -> Self {
        let table = match fs::read_to_string(&path) {
            Ok(text) => text.parse().ok(),
            Err(_) => Some(Table::new()),
        };
        ConfigFile { path, table }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_broken(&self) -> bool {
        self.table.is_none()
    }

    fn get(&self, key: &str) -> Option<&Value> {
        let mut parts = key.split('.');
        let mut value = self.table.as_ref()?.get(parts.next()?)?;
        for part in parts {
            value = value.get(part)?;
        }
        Some(value)
    }

    /// The setting, or what is used without it.
    pub fn value(&self, row: &Row) -> Option<Value> {
        self.get(&row.key).or(row.default.as_ref()).cloned()
    }

    pub fn is_on(&self, row: &Row) -> bool {
        (self.value(row)).is_some_and(|value| value.as_bool() == Some(true))
    }

    pub fn number(&self, row: &Row) -> f32 {
        match self.value(row) {
            Some(Value::Float(number)) => number as f32,
            Some(Value::Integer(number)) => number as f32,
            _ => row.from,
        }
    }

    pub fn text(&self, row: &Row) -> String {
        match self.value(row) {
            Some(Value::String(text)) => text,
            Some(value) => value.to_string(),
            None => String::new(),
        }
    }

    pub fn set(&mut self, key: &str, value: Value) {
        let Some(mut table) = self.table.as_mut() else {
            return;
        };
        let (path, name) = key.rsplit_once('.').unwrap_or(("", key));
        for part in path.split('.').filter(|part| !part.is_empty()) {
            let below = table.entry(part).or_insert_with(|| Table::new().into());
            match below {
                Value::Table(below) => table = below,
                _ => return eprintln!("{key} is something else in this file"),
            }
        }
        table.insert(name.into(), value);
        let text = self.table.as_ref().map(Table::to_string);
        if let Err(err) = config::write(&self.path, &text.unwrap_or_default()) {
            eprintln!("Couldn't save {}: {err}", self.path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REX: &str = "command = 'sh'\nname = 'rex'\nconfig = 'rex/config.toml'\n\
        [[pages]]\nname = ['Look', 'Vzhled']\n\
        [[pages.rows]]\nkind = 'slider'\nkey = 'look.font_size'\nname = 'Size'\ndefault = 13\n\
        from = 6\nto = 32\nstep = 1\n\
        [[pages.rows]]\nkind = 'switch'\nkey = 'bell'\ndefault = true\n";

    #[test]
    fn describing_an_app() {
        let folder = env::temp_dir().join(format!("app-settings-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("rex.toml");
        fs::write(&file, REX).unwrap();
        let app = read(&file).unwrap();
        assert_eq!(app.pages[0].name.all(), ["Look", "Vzhled"]);
        for path in ["../x", "/etc/x", ""] {
            fs::write(&file, REX.replace("rex/config.toml", path)).unwrap();
            assert!(read(&file).is_err(), "{path}");
        }

        // Changing one setting leaves the others alone.
        let rows = &app.pages[0].rows;
        let path = folder.join("config.toml");
        fs::write(&path, "own = 1\n[look]\ntheme = 'x'\n").unwrap();
        let mut config = ConfigFile::at(path.clone());
        assert_eq!(config.number(&rows[0]), 13.0);
        assert!(config.is_on(&rows[1]));
        config.set("look.font_size", 15.into());
        config.set("bell", false.into());
        config.set("keys.tabs.new", "Ctrl+T".into());
        let config = ConfigFile::at(path.clone());
        assert_eq!(config.number(&rows[0]), 15.0);
        assert!(!config.is_on(&rows[1]));
        let text = fs::read_to_string(&path).unwrap();
        for part in ["own = 1", "theme = \"x\"", "new = \"Ctrl+T\""] {
            assert!(text.contains(part), "{text}");
        }

        // A file with a mistake isn't touched.
        fs::write(&path, "a = = 1").unwrap();
        let mut config = ConfigFile::at(path.clone());
        assert!(config.is_broken());
        config.set("bell", false.into());
        assert_eq!(fs::read_to_string(&path).unwrap(), "a = = 1");
        fs::remove_dir_all(folder).unwrap();
    }
}
