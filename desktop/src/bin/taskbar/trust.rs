// SPDX-License-Identifier: GPL-3.0-only

//! Files on the desktop that start an app.
//!
//! Such a file can come out of an archive from the internet, call itself
//! "Firefox" and run anything. Unless it belongs to an installed app, this asks
//! the first time, and shows what it would really run.

use std::path::{Path, PathBuf};

use desktop::{
    apps::{self, App},
    canvas::Rect,
    files::Entry,
    lang::t,
    ui::{Align, Kind, SMALL, TEXT, Ui},
};

use crate::{Taskbar, popups::Popup};

/// A longer command can't be started here: it could hide what it does.
const LINES: usize = 14;

/// The file and what it runs: if either changes, the user is asked again.
fn mark(path: &Path, app: &App) -> String {
    format!("{} = {:?}", path.display(), app.command)
}

impl Taskbar {
    /// `area` is where the question can open, on the desktop.
    pub fn open_entry(&mut self, entry: &Entry, area: Rect) {
        if let Some(app) = &entry.app
            && !apps::is_installed(&entry.path)
            && !(self.config.desktop_icons.trusted).contains(&mark(&entry.path, app))
        {
            let question = Popup::Trust(entry.path.clone());
            if self.icons.window.is_some() {
                return self.open_on_icons(question, 230.0, area);
            }
            // There are no icons on the desktop, it came from the Start menu.
            let bar = self.last_bar.min(self.bars.len().saturating_sub(1));
            return self.toggle(question, bar, area);
        }
        entry.open(&self.config.modules);
    }

    pub fn draw_trust(&mut self, ui: &mut Ui, panel: Rect, path: &PathBuf) -> f32 {
        // Read again, so that what is shown is also what runs.
        let entry = Entry::new(path.clone());
        let Some(app) = &entry.app else {
            self.close_popup();
            return panel.y;
        };
        let area = Rect::new(panel.x + 16.0, panel.y + 12.0, panel.w - 32.0, 22.0);
        let title = format!("{} „{}“?", t("Start", "Spustit"), app.name);
        ui.text(area, Align::Left, ui.bold(TEXT), &title);
        let mut y = area.bottom() + 4.0;
        let text = t(
            "This isn't an installed app. Only start it if you know where the file comes from. \
             It runs:",
            "Tohle není nainstalovaná aplikace. Spusťte ji, jen když víte, odkud soubor je. \
             Spustí se:",
        );
        y += ui.paragraph(area.x, y, area.w, ui.dim(SMALL), text) + 4.0;
        let style = ui.style(SMALL);
        // Empty lines can't push the rest away.
        let words = app.command.join(" ");
        let command: Vec<&str> = words.split_whitespace().collect();
        let lines = ui.lines(&command.join(" "), style, area.w, LINES + 1);
        let too_long = lines.len() > LINES;
        for line in lines.into_iter().take(LINES) {
            ui.text(
                Rect::new(area.x, y, area.w, 18.0),
                Align::Left,
                style,
                &line,
            );
            y += 18.0;
        }
        if too_long {
            let text = t(
                "It is longer than this, so it can't be started from here.",
                "Je to ještě delší, takže se to odsud spustit nedá.",
            );
            y += 6.0 + ui.paragraph(area.x, y + 6.0, area.w, ui.dim(SMALL), text);
        }
        y += 12.0;
        let half = (area.w - 8.0) / 2.0;
        let button = |index: f32| Rect::new(area.x + index * (half + 8.0), y, half, 32.0);
        // The safe one is the one that stands out.
        let cancel = t("Cancel", "Zrušit");
        if ui.button("keep", button(1.0), cancel, Kind::Accent) {
            self.close_popup();
        } else if !too_long && ui.button("start", button(0.0), t("Start", "Spustit"), Kind::Normal)
        {
            self.close_popup();
            let mark = mark(path, app);
            self.change_config(|config| config.desktop_icons.trusted.push(mark));
            entry.open(&self.config.modules);
        }
        y + 44.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_command_needs_another_yes() {
        let app = |command: &str| {
            let mut app = App::unknown("game");
            app.command = vec!["sh".into(), "-c".into(), command.into()];
            app
        };
        let path = Path::new("/home/a/Desktop/Game.desktop");
        assert_eq!(mark(path, &app("game")), mark(path, &app("game")));
        assert_ne!(mark(path, &app("game")), mark(path, &app("game; evil")));
        let mut split = app("game");
        split.command = vec!["sh -c".into(), "game".into()];
        assert_ne!(mark(path, &app("game")), mark(path, &split));
        assert_ne!(
            mark(path, &app("game")),
            mark(Path::new("/b"), &app("game"))
        );
    }
}
