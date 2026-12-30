// SPDX-License-Identifier: GPL-3.0-only

//! Which app opens what. All desktops keep this in the same file.

use std::{fs, io, path::PathBuf};

use crate::{
    apps::App,
    config::{config_home, write},
    ini,
    lang::t,
    system::output,
};

const SECTION: &str = "Default Applications";

/// Things that people want to choose an app for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Purpose {
    Web,
    Mail,
    Files,
    Text,
    Pictures,
    Music,
    Videos,
    Documents,
    Archives,
}

impl Purpose {
    pub const ALL: [Purpose; 9] = [
        Purpose::Web,
        Purpose::Mail,
        Purpose::Files,
        Purpose::Text,
        Purpose::Pictures,
        Purpose::Music,
        Purpose::Videos,
        Purpose::Documents,
        Purpose::Archives,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Purpose::Web => t("Web browser", "Webový prohlížeč"),
            Purpose::Mail => t("E-mail", "E-mail"),
            Purpose::Files => t("Folders", "Složky"),
            Purpose::Text => t("Text files", "Textové soubory"),
            Purpose::Pictures => t("Pictures", "Obrázky"),
            Purpose::Music => t("Music", "Hudba"),
            Purpose::Videos => t("Videos", "Videa"),
            Purpose::Documents => t("PDF documents", "Dokumenty PDF"),
            Purpose::Archives => t("Archives, like zip", "Archivy, třeba zip"),
        }
    }

    /// The first one decides which apps can do it.
    fn kinds(self) -> &'static [&'static str] {
        match self {
            Purpose::Web => &[
                "x-scheme-handler/http",
                "x-scheme-handler/https",
                "text/html",
            ],
            Purpose::Mail => &["x-scheme-handler/mailto"],
            Purpose::Files => &["inode/directory"],
            Purpose::Text => &["text/plain"],
            Purpose::Pictures => &[
                "image/png",
                "image/jpeg",
                "image/webp",
                "image/gif",
                "image/bmp",
                "image/svg+xml",
            ],
            Purpose::Music => &[
                "audio/mpeg",
                "audio/flac",
                "audio/ogg",
                "audio/x-wav",
                "audio/mp4",
            ],
            Purpose::Videos => &[
                "video/mp4",
                "video/x-matroska",
                "video/webm",
                "video/quicktime",
                "video/x-msvideo",
            ],
            Purpose::Documents => &["application/pdf"],
            Purpose::Archives => &[
                "application/zip",
                "application/x-7z-compressed",
                "application/x-compressed-tar",
                "application/x-tar",
                "application/vnd.rar",
            ],
        }
    }

    pub fn fits(self, app: &App) -> bool {
        app.kinds.iter().any(|kind| kind == self.kinds()[0])
    }
}

/// The `App::id` for each purpose, empty if there is none. This takes a moment.
pub fn read() -> Vec<(Purpose, String)> {
    let ask = |purpose: Purpose| {
        let kind = purpose.kinds()[0];
        let answer = output("xdg-mime", &["query", "default", kind]).unwrap_or_default();
        let id = answer.trim().trim_end_matches(".desktop").to_string();
        (purpose, id)
    };
    // Each question takes a fifth of a second, so all of them are asked at once.
    std::thread::scope(|scope| {
        let threads = Purpose::ALL.map(|purpose| scope.spawn(move || ask(purpose)));
        threads
            .into_iter()
            .flat_map(|thread| thread.join())
            .collect()
    })
}

fn file() -> PathBuf {
    config_home().join("mimeapps.list")
}

pub fn choose(purpose: Purpose, app: &str) -> io::Result<()> {
    let old = match fs::read_to_string(file()) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        text => text?,
    };
    write(&file(), &changed(&old, purpose, app))
}

fn changed(old: &str, purpose: Purpose, app: &str) -> String {
    let app = format!("{app}.desktop");
    let kinds = purpose.kinds().iter();
    kinds.fold(old.to_string(), |text, kind| {
        ini::set(&text, SECTION, kind, Some(&app))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_choices_stay() {
        let old = "[Added Associations]\ntext/html=a.desktop;\n\n\
                   [Default Applications]\ntext/plain=vim.desktop\ntext/html=old.desktop\n";
        let new = changed(old, Purpose::Web, "firefox");
        let get = |kind| ini::get(&new, SECTION, kind);
        assert_eq!(get("text/html"), Some("firefox.desktop"));
        assert_eq!(get("x-scheme-handler/https"), Some("firefox.desktop"));
        assert_eq!(get("text/plain"), Some("vim.desktop"));
        let added = ini::get(&new, "Added Associations", "text/html");
        assert_eq!(added, Some("a.desktop;"));
    }
}
