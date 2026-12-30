// SPDX-License-Identifier: GPL-3.0-only

//! Finds the files of icons. A theme has thousands of them in many folders, so
//! the names are read once and kept.

use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// A program may have been installed in the meantime, so an icon that is missing
/// is searched again when the list is older than this.
const OLD: Duration = Duration::from_secs(10);

static THEMES: Mutex<Option<HashMap<String, Arc<Theme>>>> = Mutex::new(None);

struct Theme {
    read: Instant,
    parents: Vec<String>,
    folders: Vec<Folder>,
    /// By the name of the icon: the folder it is in, and whether it is a drawing.
    icons: HashMap<Box<str>, Vec<(u16, bool)>>,
}

struct Folder {
    path: PathBuf,
    /// The sizes that its icons are good for.
    sizes: (u32, u32),
}

/// The best file for this icon, in the theme or the ones it is based on.
/// Drawings (svg) are sharp in every size, so they are preferred.
pub fn find(icon: &str, theme: &str, size: u32) -> Option<PathBuf> {
    // Another try with new lists, but only if some of them are old.
    find_in(icon, theme, size, Duration::MAX).or_else(|| find_in(icon, theme, size, OLD))
}

fn find_in(icon: &str, theme: &str, size: u32, old: Duration) -> Option<PathBuf> {
    let themes = family(theme, old);
    for drawings in [true, false] {
        // The themes have no larger drawings.
        let size = if drawings { size.min(64) } else { size };
        let mut files = themes.iter().filter_map(|theme| {
            let places = theme.icons.get(icon)?.iter();
            let (folder, drawing) = places
                .filter(|(_, drawing)| *drawing || !drawings)
                .min_by_key(|(folder, _)| {
                    let folder = &theme.folders[*folder as usize];
                    // Larger ones have more details.
                    (folder.distance(size), Reverse(folder.sizes.1))
                })?;
            let end = if *drawing { "svg" } else { "png" };
            let folder = &theme.folders[*folder as usize].path;
            Some(folder.join(format!("{icon}.{end}")))
        });
        if let Some(file) = files.next() {
            return Some(file);
        }
    }
    let loose = |end| Path::new("/usr/share/pixmaps").join(format!("{icon}.{end}"));
    ["svg", "png"].map(loose).into_iter().find(|f| f.is_file())
}

/// The theme, the ones it is based on, and the one that every program uses.
fn family(name: &str, old: Duration) -> Vec<Arc<Theme>> {
    let mut names = vec![name.to_string()];
    let mut family = Vec::new();
    let mut at = 0;
    while at < names.len() {
        let theme = get(&names[at], old);
        for parent in &theme.parents {
            if !names.contains(parent) && parent != "hicolor" {
                names.push(parent.clone());
            }
        }
        family.push(theme);
        at += 1;
    }
    if name != "hicolor" {
        family.push(get("hicolor", old));
    }
    family
}

fn get(name: &str, old: Duration) -> Arc<Theme> {
    let mut themes = THEMES.lock().unwrap_or_else(|broken| broken.into_inner());
    let themes = themes.get_or_insert_default();
    match themes.get(name) {
        Some(theme) if theme.read.elapsed() < old => theme.clone(),
        _ => {
            let theme = Arc::new(Theme::read(name, &places()));
            themes.insert(name.into(), theme.clone());
            theme
        }
    }
}

/// Where themes are installed.
pub fn places() -> Vec<PathBuf> {
    let home = env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let own = env::var_os("XDG_DATA_HOME")
        .filter(|path| !path.is_empty())
        .map_or_else(|| home.join(".local/share"), PathBuf::from);
    let shared = env::var("XDG_DATA_DIRS").unwrap_or_default();
    let shared = match shared.is_empty() {
        true => "/usr/local/share:/usr/share",
        false => &shared,
    };
    let mut places = vec![home.join(".icons"), own.join("icons")];
    places.extend(shared.split(':').map(|path| Path::new(path).join("icons")));
    let mut seen = HashSet::new();
    places.retain(|place| seen.insert(place.clone()));
    places
}

impl Folder {
    /// How far its icons are from this size.
    fn distance(&self, size: u32) -> u32 {
        let (least, most) = self.sizes;
        least.saturating_sub(size).max(size.saturating_sub(most))
    }
}

impl Theme {
    fn read(name: &str, places: &[PathBuf]) -> Self {
        let mut theme = Theme {
            read: Instant::now(),
            parents: Vec::new(),
            folders: Vec::new(),
            icons: HashMap::new(),
        };
        let places: Vec<PathBuf> = places.iter().map(|place| place.join(name)).collect();
        let about = (places.iter()).find_map(|p| fs::read_to_string(p.join("index.theme")).ok());
        let Some(about) = about.filter(|_| !name.is_empty()) else {
            return theme;
        };
        for part in about.split("\n[") {
            let (title, lines) = part.split_once(']').unwrap_or_default();
            let value = |key: &str| {
                let mut lines = lines.lines().filter_map(|line| line.split_once('='));
                lines
                    .find(|(name, _)| name.trim() == key)
                    .map(|(_, value)| value.trim())
            };
            let number = |key: &str| value(key).and_then(|value| value.parse::<u32>().ok());
            if title.trim_start_matches('[') == "Icon Theme" {
                let parents = value("Inherits").unwrap_or_default().split(',');
                let parents = parents.map(|name| name.trim().to_string());
                theme.parents = parents.filter(|name| !name.is_empty()).collect();
            }
            // Those for sharper screens are the same pictures.
            let Some(size) = number("Size").filter(|_| number("Scale").unwrap_or(1) == 1) else {
                continue;
            };
            let (least, most) = (number("MinSize"), number("MaxSize"));
            let near = number("Threshold").unwrap_or(2);
            let sizes = match value("Type") {
                Some("Fixed") => (size, size),
                Some("Scalable") => (least.unwrap_or(size), most.unwrap_or(size)),
                _ => (size.saturating_sub(near), size + near),
            };
            for place in &places {
                theme.add(place.join(title), sizes);
            }
        }
        theme
    }

    fn add(&mut self, path: PathBuf, sizes: (u32, u32)) {
        let Ok(files) = fs::read_dir(&path) else {
            return;
        };
        let index = self.folders.len() as u16;
        for file in files.flatten() {
            let name = file.file_name();
            let Some((name, end)) = name.to_str().and_then(|name| name.rsplit_once('.')) else {
                continue;
            };
            if end != "svg" && end != "png" {
                continue;
            }
            let place = (index, end == "svg");
            match self.icons.get_mut(name) {
                Some(places) => places.push(place),
                None => {
                    self.icons.insert(name.into(), vec![place]);
                }
            }
        }
        self.folders.push(Folder { path, sizes });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_best_size_and_the_parents() {
        let place = env::temp_dir().join(format!("icon-theme-{}", std::process::id()));
        let write = |file: &str, text: &str| {
            let file = place.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        write(
            "mine/index.theme",
            "[Icon Theme]\nName=Mine\nInherits=other, hicolor\n\n\
             [16/apps]\nSize=16\nType=Fixed\n[big]\nSize=48\nMinSize=32\nMaxSize=256\nType=Scalable\n\
             [16@2x]\nSize=16\nScale=2\n",
        );
        write("mine/16/apps/editor.svg", "");
        write("mine/big/editor.svg", "");
        write("mine/big/photo.png", "");
        write("mine/big/notes.txt", "");
        write("mine/16@2x/sharp.png", "");
        let theme = Theme::read("mine", std::slice::from_ref(&place));
        assert_eq!(theme.parents, ["other", "hicolor"]);
        assert_eq!(theme.folders.len(), 2);
        assert_eq!(theme.icons["editor"], [(0, true), (1, true)]);
        assert_eq!(theme.icons["photo"], [(1, false)]);
        assert!(!theme.icons.contains_key("notes") && !theme.icons.contains_key("sharp"));
        assert_eq!(theme.folders[0].distance(48), 32);
        assert_eq!(theme.folders[1].distance(48), 0);
        assert_eq!(theme.folders[1].distance(20), 12);
        fs::remove_dir_all(place).unwrap();
    }

    #[test]
    fn unknown_icons_are_none() {
        assert_eq!(find("there-is-no-such-icon", "no-such-theme", 48), None);
        assert_eq!(find("", "hicolor", 48), None);
    }
}
