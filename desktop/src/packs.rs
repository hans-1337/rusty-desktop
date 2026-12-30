// SPDX-License-Identifier: GPL-3.0-only

//! Icon themes, mouse pointers and fonts: which ones there are, and installing
//! more of them from a file.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use tiny_skia::{ColorU8, Pixmap};

use crate::{
    config::data_home,
    files::{file_name, move_to_trash, read_small, user_folder},
    icon_theme, icons, ini,
    lang::t,
    system::{output, run},
};

/// Icons that every theme should have, to show what it looks like.
const SAMPLES: [&str; 5] = [
    "folder",
    "text-x-generic",
    "utilities-terminal",
    "image-x-generic",
    "user-trash",
];
/// The size of the samples, for screens with a high resolution as well.
pub const SAMPLE: u32 = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Icons,
    Pointer,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pack {
    pub kind: Kind,
    /// The name of its folder, this is what the settings use.
    pub id: String,
    pub name: String,
    pub samples: Vec<Pixmap>,
    /// Its folder, if the user installed it. Others belong to the system.
    pub own: Option<PathBuf>,
}

/// Everything that is installed. This takes a moment.
pub fn read() -> Vec<Pack> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut packs = BTreeMap::new();
    for place in icon_theme::places() {
        for folder in fs::read_dir(&place).into_iter().flatten().flatten() {
            let path = folder.path();
            let id = file_name(&path);
            let own = path.starts_with(&home).then(|| path.clone());
            for pack in look_at(&path, &id, own) {
                packs
                    .entry((
                        pack.name.to_lowercase(),
                        pack.kind == Kind::Icons,
                        id.clone(),
                    ))
                    .or_insert(pack);
            }
        }
    }
    packs.into_values().collect()
}

/// One folder can have both.
fn look_at(path: &Path, id: &str, own: Option<PathBuf>) -> Vec<Pack> {
    let index = read_small(&path.join("index.theme")).unwrap_or_default();
    let index = String::from_utf8_lossy(&index);
    let get = |key: &str| ini::get(&index, "Icon Theme", key);
    // These only pass on another one, or fill the gaps of others.
    if ["default", "hicolor", "locolor"].contains(&id) || get("Hidden") == Some("true") {
        return Vec::new();
    }
    let name = get("Name").filter(|name| !name.is_empty()).unwrap_or(id);
    let pack = |kind, samples| Pack {
        kind,
        id: id.into(),
        name: name.into(),
        samples,
        own: own.clone(),
    };
    let mut packs = Vec::new();
    if get("Directories").is_some_and(|folders| !folders.is_empty()) {
        let samples = (SAMPLES.iter())
            .filter_map(|icon| icons::load(&icon_theme::find(icon, id, SAMPLE)?, SAMPLE))
            .collect();
        packs.push(pack(Kind::Icons, samples));
    }
    let pointers = path.join("cursors");
    if pointers.is_dir() {
        let samples = [
            ["left_ptr", "default"],
            ["hand2", "pointer"],
            ["xterm", "text"],
        ]
        .iter()
        .filter_map(|names| {
            let file = names
                .iter()
                .find_map(|name| read_small(&pointers.join(name)).ok())?;
            pointer_picture(&file, SAMPLE)
        })
        .collect();
        packs.push(pack(Kind::Pointer, samples));
    }
    packs
}

/// The first picture in a pointer file, in the size that fits best. The format is
/// a list of (kind, size, position), then the pictures.
fn pointer_picture(file: &[u8], size: u32) -> Option<Pixmap> {
    const PICTURE: u32 = 0xfffd_0002;
    let number = |at: usize| -> Option<u32> {
        let bytes = file.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    if file.get(..4)? != b"Xcur" {
        return None;
    }
    let count = number(12)?.min(1000) as usize;
    let start = number(4)? as usize;
    let (_, place) = (0..count)
        .filter_map(|index| {
            let at = start.checked_add(index * 12)?;
            let is_picture = number(at)? == PICTURE;
            is_picture.then_some((number(at + 4)?.abs_diff(size), number(at + 8)? as usize))
        })
        .min()?;
    let (width, height) = (number(place.checked_add(16)?)?, number(place + 20)?);
    if width == 0 || height == 0 || width > 512 || height > 512 {
        return None;
    }
    let from = place + 36;
    let data = file.get(from..from.checked_add((width * height * 4) as usize)?)?;
    let mut picture = Pixmap::new(width, height)?;
    for (pixel, color) in picture.pixels_mut().iter_mut().zip(data.chunks_exact(4)) {
        // The colors are multiplied by the opacity already, like ours.
        let [blue, green, red, opacity] = [color[0], color[1], color[2], color[3]];
        *pixel = ColorU8::from_rgba(red, green, blue, 255).premultiply();
        if opacity < 255 {
            let [red, green, blue] = [red, green, blue].map(|part| part.min(opacity));
            *pixel = tiny_skia::PremultipliedColorU8::from_rgba(red, green, blue, opacity)?;
        }
    }
    icons::resize(picture, size)
}

/// The families of all fonts, for the search.
pub fn fonts() -> Vec<String> {
    let list = output("fc-list", &[":", "family"]).unwrap_or_default();
    let mut fonts: Vec<String> = (list.lines())
        // Other names of the same font come after a comma.
        .filter_map(|line| line.split(',').next())
        .map(|name| name.replace('\\', "").trim().to_string())
        .filter(|name| !name.is_empty() && !name.starts_with('.'))
        .collect();
    fonts.sort_by_cached_key(|name| name.to_lowercase());
    fonts.dedup();
    fonts
}

fn is_font(path: &Path) -> bool {
    let ending = path
        .extension()
        .map(|end| end.to_string_lossy().to_lowercase());
    ending.is_some_and(|end| ["ttf", "otf", "ttc"].contains(&end.as_str()))
}

fn is_archive(path: &Path) -> bool {
    let name = file_name(path).to_lowercase();
    [
        ".zip", ".tar.gz", ".tgz", ".tar.xz", ".txz", ".tar.bz2", ".tar.zst", ".tar", ".7z",
    ]
    .iter()
    .any(|end| name.ends_with(end))
}

/// Files in the folder for downloads that could be a pack, the newest first.
pub fn downloads() -> Vec<PathBuf> {
    let files = fs::read_dir(user_folder("DOWNLOAD", "Downloads"));
    let mut files: Vec<_> = (files.into_iter().flatten().flatten())
        .map(|file| file.path())
        .filter(|path| path.is_file() && (is_font(path) || is_archive(path)))
        .filter_map(|path| Some((path.metadata().ok()?.modified().ok()?, path)))
        .collect();
    files.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    files.into_iter().map(|(_, path)| path).take(6).collect()
}

/// Returns what was installed, to tell the user.
pub fn install(file: &Path) -> Result<Vec<String>, String> {
    let result = install_into(file, &data_home());
    if result.as_ref().is_ok_and(|names| !names.is_empty()) {
        // So that all programs find the new fonts.
        let _ = run("fc-cache", &[]);
    }
    result
}

fn install_into(file: &Path, data: &Path) -> Result<Vec<String>, String> {
    let wrong = |err: io::Error| format!("{}: {err}", file_name(file));
    if !file.is_file() {
        return Err(t("This file doesn't exist", "Tento soubor neexistuje").into());
    }
    if is_font(file) {
        let place = data.join("fonts").join(file_name(file));
        fs::create_dir_all(data.join("fonts")).map_err(wrong)?;
        fs::copy(file, place).map_err(wrong)?;
        return Ok(vec![file_name(file)]);
    }
    if !is_archive(file) {
        let text = t(
            "This isn't a font or an archive with a pack",
            "Tohle není písmo ani archiv s balíčkem",
        );
        return Err(text.into());
    }
    // On the same disk as the final place, so that moving is quick.
    let folder = data.join(format!(".new-pack-{}", std::process::id()));
    fs::create_dir_all(&folder).map_err(wrong)?;
    let result = unpack(file, &folder).and_then(|()| sort_in(&folder, data, file).map_err(wrong));
    if let Err(err) = fs::remove_dir_all(&folder) {
        eprintln!("Couldn't clean up {}: {err}", folder.display());
    }
    let names = result?;
    if names.is_empty() {
        let text = t(
            "There are no icons, pointers or fonts in it",
            "Nejsou v něm žádné ikony, ukazatele ani písma",
        );
        return Err(text.into());
    }
    Ok(names)
}

/// Neither of these programs writes outside of the folder: names with ".." or a
/// "/" in front, and ways through links, are refused.
fn unpack(file: &Path, folder: &Path) -> Result<(), String> {
    let program = match crate::modules::installed("bsdtar") {
        true => "bsdtar",
        false => "tar",
    };
    let status = Command::new(program)
        .arg("-xf")
        .arg(file)
        .arg("-C")
        .arg(folder)
        .args(["--no-same-owner", "--no-same-permissions"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        _ => Err(t("Couldn't unpack this file", "Soubor se nepodařilo rozbalit").into()),
    }
}

/// Never empty, or the folder with all the packs would be meant.
fn name_of(archive: &Path, otherwise: &str) -> String {
    let name = file_name(archive);
    let name = name.trim_start_matches('.').split('.').next();
    let name = name.filter(|name| !name.is_empty());
    name.unwrap_or(otherwise).into()
}

/// Finds packs in what was unpacked, and moves them to where they belong.
fn sort_in(folder: &Path, data: &Path, file: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    let mut fonts = Vec::new();
    find(folder, 0, &mut |path, is_theme| {
        if !is_theme {
            fonts.push(path.to_path_buf());
            return Ok(());
        }
        // A pack that is right at the top is called like the archive.
        let name = match path == folder {
            true => name_of(file, "pack"),
            false => file_name(path),
        };
        let place = data.join("icons").join(&name);
        fs::create_dir_all(data.join("icons"))?;
        if place.exists() {
            // The old version can still be taken back from there.
            move_to_trash(&place)?;
        }
        fs::rename(path, &place)?;
        if path == folder {
            // `install_into` cleans it up.
            fs::create_dir_all(folder)?;
        }
        names.push(name);
        Ok(())
    })?;
    if names.is_empty() && !fonts.is_empty() {
        let name = name_of(file, "fonts");
        let place = data.join("fonts").join(&name);
        fs::create_dir_all(&place)?;
        for font in &fonts {
            fs::copy(font, place.join(file_name(font)))?;
        }
        names.push(name);
    }
    Ok(names)
}

type Found<'a> = dyn FnMut(&Path, bool) -> io::Result<()> + 'a;

/// Calls `found` for each theme, and for each font. Links aren't followed.
fn find(folder: &Path, depth: u32, found: &mut Found) -> io::Result<()> {
    if folder.join("index.theme").is_file() || folder.join("cursors").is_dir() {
        return found(folder, true);
    }
    if depth > 5 {
        return Ok(());
    }
    for entry in fs::read_dir(folder)?.flatten() {
        let (path, kind) = (entry.path(), entry.file_type()?);
        if file_name(&path).starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            find(&path, depth + 1, found)?;
        } else if kind.is_file() && is_font(&path) {
            found(&path, false)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("packs-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn names_of_archives_are_never_empty() {
        let name = |file: &str| name_of(Path::new(file), "pack");
        assert_eq!(name("/a/Nice.tar.gz"), "Nice");
        assert_eq!(name("/a/.theme.zip"), "theme");
        // Otherwise, the folder with all packs would go to the trash.
        assert_eq!(name("/a/...zip"), "zip");
        assert_eq!(name("/a/..."), "pack");
    }

    #[test]
    fn pointers_that_never_end_are_refused() {
        assert!(read_small(Path::new("/dev/zero")).is_err());
        assert!(read_small(Path::new("/proc/self")).is_err());
    }

    #[test]
    fn packs_are_found_in_archives() {
        let folder = folder("install");
        let pack = folder.join("in/some-pack-1.0/My Icons");
        fs::create_dir_all(pack.join("48/places")).unwrap();
        fs::write(pack.join("index.theme"), "[Icon Theme]\nName=My\n").unwrap();
        fs::write(folder.join("in/readme.txt"), "hello").unwrap();
        let archive = folder.join("some-pack.tar.gz");
        let tar = Command::new("tar")
            .args(["-czf".as_ref(), archive.as_os_str(), "-C".as_ref()])
            .args([folder.join("in").as_os_str(), ".".as_ref()])
            .status();
        assert!(tar.unwrap().success());
        let data = folder.join("data");
        assert_eq!(install_into(&archive, &data).unwrap(), ["My Icons"]);
        assert!(data.join("icons/My Icons/48/places").is_dir());
        // Nothing is left behind.
        assert_eq!(fs::read_dir(&data).unwrap().count(), 1);

        fs::write(folder.join("Nice.TTF"), "font").unwrap();
        install_into(&folder.join("Nice.TTF"), &data).unwrap();
        assert!(data.join("fonts/Nice.TTF").is_file());
        assert!(install_into(&folder.join("in/readme.txt"), &data).is_err());
        assert!(install_into(&folder.join("missing.zip"), &data).is_err());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn pointer_files() {
        // One picture with two pixels, the second one is half see-through.
        let numbers: [u32; 18] = [
            0,
            16,
            0x10000,
            1,
            0xfffd_0002,
            24,
            28,
            36,
            0xfffd_0002,
            24,
            1,
            2,
            1,
            0,
            0,
            0,
            0xff10_2030,
            0x8040_4040,
        ];
        let mut file: Vec<u8> = numbers.iter().flat_map(|it| it.to_le_bytes()).collect();
        file[..4].copy_from_slice(b"Xcur");
        assert!(pointer_picture(&file, 24).is_some());
        // Broken files are no problem.
        for length in 0..file.len() {
            assert!(pointer_picture(&file[..length], 24).is_none());
        }
        for index in 4..file.len() {
            let mut broken = file.clone();
            broken[index] = 0xff;
            let _ = pointer_picture(&broken, 24);
        }
    }
}
