// SPDX-License-Identifier: GPL-3.0-only

//! The page about how the lock screen looks. Rusty Lock has its own file for
//! that, and also draws the pictures on this page.

use std::{env, fs, io::ErrorKind, path::PathBuf, process::Command, thread};

use desktop::{
    canvas::Rect,
    config::{config_home, write},
    icons::scaled,
    lang::t,
    live,
    modules::{Module, RUSTY_LOCK},
    system::power::is_laptop,
    theme::parse,
    ui::{Align, Kind, SMALL, Ui},
};
use tiny_skia::Pixmap;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, Value, value};

use crate::{Loaded, Settings, lock::start, look::full_path, rows::Rows};

/// The names that `rusty-lock --style` knows.
const STYLES: [&str; 7] = [
    "simple",
    "bare",
    "poster",
    "tide",
    "orbit",
    "night",
    "dashboard",
];

fn style_name(style: &str) -> &'static str {
    match style {
        "bare" => t("Bare", "Holá"),
        "poster" => t("Poster", "Plakát"),
        "tide" => t("Tide", "Příliv"),
        "orbit" => t("Orbit", "Oběžnice"),
        "night" => t("Night", "Noc"),
        "dashboard" => t("Dashboard", "Přehled"),
        _ => t("Simple", "Jednoduchá"),
    }
}

const WIDGETS: [&str; 7] = [
    "clock", "analog", "date", "calendar", "battery", "hardware", "text",
];

fn widget_name(kind: &str) -> &'static str {
    match kind {
        "analog" => t("Clock with hands", "Ručičkové hodiny"),
        "date" => t("Date", "Datum"),
        "calendar" => t("Calendar", "Kalendář"),
        "battery" => t("Battery", "Baterie"),
        "hardware" => t("Processor and memory", "Procesor a paměť"),
        "text" => t("Text", "Text"),
        _ => t("Clock", "Hodiny"),
    }
}

/// A picture from Rusty Lock.
pub struct LockPicture {
    /// The place in `STYLES`, or `None` for the current settings.
    style: Option<usize>,
    /// The settings that it was made with.
    key: String,
    picture: Option<Pixmap>,
}

#[derive(Default)]
pub struct LockPictures {
    current: Option<Pixmap>,
    current_key: String,
    styles: [Option<Pixmap>; STYLES.len()],
    styles_key: String,
    /// One after the other, so that moving a slider doesn't start hundreds.
    busy: bool,
}

const LARGE: (u32, u32) = (560, 350);
const SMALL_ONE: (u32, u32) = (208, 130);

/// Lets Rusty Lock draw itself.
fn picture(style: Option<usize>, scale: f32) -> Option<Pixmap> {
    let folder = env::var_os("XDG_RUNTIME_DIR").map_or_else(env::temp_dir, PathBuf::from);
    let name = style.map_or("now", |style| STYLES[style]);
    let file = folder.join(format!("rusty-lock-{name}-{}.png", std::process::id()));
    let (width, height) = style.map_or(LARGE, |_| SMALL_ONE);
    let size = |length: u32| ((length as f32 * scale) as u32).to_string();
    let mut command = Command::new(RUSTY_LOCK);
    command.arg("--picture").arg(&file);
    command.args([size(width), size(height)]);
    command.args(style.map(|style| STYLES[style]));
    let worked = command.status().is_ok_and(|status| status.success());
    let picture = worked.then(|| Pixmap::load_png(&file).ok()).flatten();
    let _ = fs::remove_file(file);
    picture
}

impl LockPictures {
    pub fn loaded(&mut self, new: LockPicture) {
        match new.style {
            Some(style) => {
                self.styles[style] = new.picture;
                // The last one, so all of them are up to date.
                if style + 1 == STYLES.len() {
                    self.styles_key = new.key;
                    self.busy = false;
                }
            }
            None => {
                self.busy = false;
                self.current = new.picture;
                self.current_key = new.key;
            }
        }
    }
}

impl Settings {
    fn update_lock_pictures(&mut self, scale: f32, file: &LockFile) {
        if self.lock_pictures.busy {
            return;
        }
        let look = &self.config.look;
        let styles_key = format!(
            "{} {} {} {} {scale}",
            look.dark, look.accent, look.wallpaper, look.font
        );
        let current_key = format!("{styles_key} {}", file.text());
        let sender = self.sender.clone();
        if self.lock_pictures.current_key != current_key {
            self.lock_pictures.busy = true;
            thread::spawn(move || {
                let _ = sender.send(Loaded::Lock(LockPicture {
                    style: None,
                    key: current_key,
                    picture: picture(None, scale),
                }));
            });
        } else if self.lock_pictures.styles_key != styles_key {
            self.lock_pictures.busy = true;
            thread::spawn(move || {
                for style in 0..STYLES.len() {
                    let _ = sender.send(Loaded::Lock(LockPicture {
                        style: Some(style),
                        key: styles_key.clone(),
                        picture: picture(Some(style), scale),
                    }));
                }
            });
        }
    }

    pub fn lock_screen_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        if Module::Lock.command(&self.config.modules).as_deref() != Some(RUSTY_LOCK) {
            let text = t(
                "This page is for Rusty Lock, the lock screen of this desktop: \
                 github.com/hans-1337/rusty-lock",
                "Tato stránka je pro Rusty Lock, zamykací obrazovku tohoto prostředí: \
                 github.com/hans-1337/rusty-lock",
            );
            return rows.text(ui, text);
        }
        let mut file = LockFile::load();
        if file.is_broken() {
            let text = t("There is a mistake in", "Chyba v souboru");
            return rows.problem(ui, &format!("{text} {}", LockFile::path().display()));
        }
        self.update_lock_pictures(ui.scale(), &file);
        self.lock_preview(ui, rows);
        self.lock_styles(ui, rows);
        self.lock_background(ui, rows, &mut file);
        password_rows(ui, rows, &mut file);
        clock_rows(ui, rows, &mut file);
        widget_rows(ui, rows, &mut file);
        other_rows(ui, rows, &mut file);
    }

    fn lock_preview(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let (width, height) = (LARGE.0 as f32, LARGE.1 as f32);
        let width = width.min(rows.width);
        let height = height * width / LARGE.0 as f32;
        let area = Rect::new(rows.x + (rows.width - width) / 2.0, rows.y, width, height);
        if let Some(picture) = &self.lock_pictures.current {
            draw(ui, picture, area);
        }
        ui.outline(area, 0.0, ui.theme.border);
        rows.y += height + 10.0;
        let text = t(
            "Move the password and the widgets",
            "Přesunout heslo a widgety",
        );
        let buttons = [(t("Open the preview", "Otevřít náhled"), Kind::Accent)];
        if rows.buttons(ui, text, &buttons).is_some() {
            start(RUSTY_LOCK, &["--preview"]);
        }
        let text = t(
            "Drag them there with the mouse. It also shows every change on this page.",
            "Tam je přetáhněte myší. Ukazuje i každou změnu na této stránce.",
        );
        rows.text(ui, text);
    }

    fn lock_styles(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.title(ui, t("Ready-made", "Hotové vzhledy"));
        rows.close(ui);
        const GAP: f32 = 10.0;
        const COLUMNS: usize = 4;
        let width = (rows.width - (COLUMNS - 1) as f32 * GAP) / COLUMNS as f32;
        let height = width * SMALL_ONE.1 as f32 / SMALL_ONE.0 as f32;
        for (index, name) in STYLES.iter().enumerate() {
            let x = rows.x + (index % COLUMNS) as f32 * (width + GAP);
            let y = rows.y + (index / COLUMNS) as f32 * (height + 32.0);
            let area = Rect::new(x, y, width, height);
            let response = ui.touch(("lock style", index), area);
            ui.fill(area, 0.0, ui.theme.card);
            if let Some(picture) = &self.lock_pictures.styles[index] {
                draw(ui, picture, area);
            }
            ui.highlight(area, 0.0, response);
            let label = Rect::new(x, area.bottom() + 3.0, width, 20.0);
            ui.text(label, Align::Left, ui.style(SMALL), style_name(name));
            if response.left() {
                let worked = Command::new(RUSTY_LOCK).args(["--style", name]).status();
                if !worked.is_ok_and(|status| status.success()) {
                    let text = t("That didn't work", "To se nepovedlo");
                    self.status.error = Some(text.into());
                }
                ui.memory.again = true;
            }
        }
        rows.y += STYLES.len().div_ceil(COLUMNS) as f32 * (height + 32.0);
        let text = t(
            "Replaces everything below. The old settings are kept in config.toml.old.",
            "Nahradí vše níže. Stará nastavení zůstanou v config.toml.old.",
        );
        rows.text(ui, text);
        rows.message(ui, &self.status);
    }

    fn lock_background(&mut self, ui: &mut Ui, rows: &mut Rows, file: &mut LockFile) {
        rows.title(ui, t("Background", "Pozadí"));
        let now = file.string("background", "picture", "auto");
        let mut values = vec!["auto".to_string(), String::new()];
        let mut labels = vec![
            t("Like the desktop", "Jako plocha").to_string(),
            t("Gradient", "Přechod").to_string(),
        ];
        for name in live::NAMES {
            values.push(format!("live:{name}"));
            labels.push(live::label(name).into());
        }
        let own = !values.contains(&now);
        if own {
            let name = now.rsplit('/').next().unwrap_or(&now);
            labels.push(name.into());
            values.push(now.clone());
        }
        let mut chosen = values.iter().position(|value| *value == now).unwrap_or(0);
        if rows.select(ui, t("Background", "Pozadí"), &labels, &mut chosen) {
            file.set("background", "picture", values[chosen].as_str());
        }
        let text = t("Picture, video or color", "Obrázek, video nebo barva");
        let help = t("Press Enter to use it", "Použije se klávesou Enter");
        let path = &mut self.texts.lock_picture;
        if rows.field(ui, text, help, "~/Pictures/…, #101014", path) {
            let full = full_path(path.trim());
            if full.is_file() || parse(path.trim()).is_some() {
                file.set("background", "picture", &*full.to_string_lossy());
                self.status.error = None;
            } else {
                let text = t("There is no such picture:", "Takový obrázek neexistuje:");
                self.status.error = Some(format!("{text} {path}"));
            }
            ui.memory.again = true;
        }
        let shown = match now.as_str() {
            "auto" => self.config.look.wallpaper.as_str(),
            now => now,
        };
        if live::scene_name(shown).is_none() && !shown.is_empty() && parse(shown).is_none() {
            let place = ("background", "blur");
            slider(
                ui,
                rows,
                file,
                place,
                t("Blur", "Rozmazání"),
                24.0,
                (0.0, 80.0, 2.0),
            );
            let text = t("Darken or lighten", "Ztmavit nebo zesvětlit");
            let place = ("background", "dim");
            slider(ui, rows, file, place, text, 0.45, (0.0, 0.9, 0.05));
        }
        if live::is_live(shown) && is_laptop() {
            let text = t("Stand still on battery", "Na baterii stát");
            switch(
                ui,
                rows,
                file,
                ("background", "still_on_battery"),
                text,
                false,
            );
        }
        let labels = [
            ("auto", t("Like the desktop", "Jako prostředí")),
            ("dark", t("Dark", "Tmavý")),
            ("light", t("Light", "Světlý")),
        ];
        choice(
            ui,
            rows,
            file,
            ("look", "theme"),
            t("Colors", "Barvy"),
            &labels,
        );
    }
}

fn draw(ui: &mut Ui, picture: &Pixmap, area: Rect) {
    let size = |length: f32| (length * ui.scale()).round() as u32;
    let (width, height) = (size(area.w), size(area.h));
    if (picture.width(), picture.height()) == (width, height) {
        ui.picture(area, picture.as_ref());
    } else if let Some(picture) = scaled(picture, width, height) {
        ui.picture(area, picture.as_ref());
    }
}

fn password_rows(ui: &mut Ui, rows: &mut Rows, file: &mut LockFile) {
    rows.title(ui, t("Password", "Heslo"));
    let labels = [
        ("box", t("Field", "Pole")),
        ("pill", t("Round field", "Oblé pole")),
        ("line", t("Line", "Linka")),
        ("dots", t("Only dots", "Jen tečky")),
        ("cells", t("Small boxes", "Políčka")),
        ("ring", t("Ring", "Kruh")),
    ];
    let place = ("password", "style");
    let style = choice(ui, rows, file, place, t("Style", "Styl"), &labels);
    if ["box", "pill", "line"].contains(&style.as_str()) {
        let place = ("password", "width");
        slider(
            ui,
            rows,
            file,
            place,
            t("Width", "Šířka"),
            320.0,
            (160.0, 600.0, 10.0),
        );
        let text = t("Button at the end", "Tlačítko na konci");
        switch(ui, rows, file, ("password", "arrow"), text, true);
    }
    if style == "box" || style == "cells" {
        let place = ("look", "corners");
        let text = t("Round corners", "Zakulacení rohů");
        slider(ui, rows, file, place, text, 12.0, (0.0, 23.0, 1.0));
    }
    if style != "ring" && style != "cells" {
        let text = t("The word \"Password\"", "Slovo „Heslo“");
        switch(ui, rows, file, ("password", "hint"), text, true);
    }
    let text = t("Hide until a key is pressed", "Skrýt do stisku klávesy");
    switch(ui, rows, file, ("look", "quiet"), text, false);
    let labels = [
        ("left", t("Left", "Vlevo")),
        ("center", t("Middle", "Uprostřed")),
        ("right", t("Right", "Vpravo")),
    ];
    let text = t("Position", "Umístění");
    choice(ui, rows, file, ("look", "position"), text, &labels);
    let text = t("Height on the screen", "Výška na obrazovce");
    slider(
        ui,
        rows,
        file,
        ("look", "height"),
        text,
        0.45,
        (0.0, 1.0, 0.05),
    );
}

fn clock_rows(ui: &mut Ui, rows: &mut Rows, file: &mut LockFile) {
    rows.title(ui, t("Clock", "Hodiny"));
    if switch(
        ui,
        rows,
        file,
        ("clock", "show"),
        t("Clock", "Hodiny"),
        true,
    ) {
        let labels = [
            ("line", t("In a line", "V řádku")),
            ("stacked", t("Below each other", "Pod sebou")),
        ];
        choice(
            ui,
            rows,
            file,
            ("clock", "style"),
            t("Style", "Styl"),
            &labels,
        );
        let labels = [
            ("light", t("Light", "Tenké")),
            ("normal", t("Normal", "Normální")),
            ("bold", t("Bold", "Tučné")),
        ];
        choice(
            ui,
            rows,
            file,
            ("clock", "weight"),
            t("Digits", "Číslice"),
            &labels,
        );
        let place = ("clock", "size");
        slider(
            ui,
            rows,
            file,
            place,
            t("Size", "Velikost"),
            112.0,
            (40.0, 320.0, 4.0),
        );
    }
    switch(
        ui,
        rows,
        file,
        ("clock", "hours24"),
        t("24 hours", "24 hodin"),
        true,
    );
    switch(
        ui,
        rows,
        file,
        ("clock", "seconds"),
        t("Seconds", "Sekundy"),
        false,
    );
    switch(ui, rows, file, ("date", "show"), t("Date", "Datum"), true);
}

fn widget_rows(ui: &mut Ui, rows: &mut Rows, file: &mut LockFile) {
    rows.title(ui, "Widgets");
    let mut removed = None;
    let mut changed = false;
    for (index, widget) in file.widgets().iter_mut().enumerate() {
        let kind = widget.get("kind").and_then(Item::as_str).unwrap_or("clock");
        let kind = kind.to_string();
        let size = number(widget.get("size")).unwrap_or(1.0);
        let card = number(widget.get("card")).unwrap_or(0.0);
        let accent = widget.get("color").and_then(Item::as_str) == Some("accent");
        let pressed = |on: bool| if on { Kind::Accent } else { Kind::Normal };
        let buttons = [
            ("−", Kind::Normal),
            ("+", Kind::Normal),
            (t("Box", "Rámeček"), pressed(card > 0.0)),
            (t("Color", "Barva"), pressed(accent)),
            (t("Remove", "Odebrat"), Kind::Normal),
        ];
        // The number keeps two of the same kind apart.
        let name = format!("{}. {}", index + 1, widget_name(&kind));
        let step = |by: f64| ((size + by).clamp(0.3, 6.0) * 10.0).round() / 10.0;
        match rows.buttons(ui, &name, &buttons) {
            Some(0) => widget["size"] = value(step(-0.1)),
            Some(1) => widget["size"] = value(step(0.1)),
            Some(2) => widget["card"] = value(if card > 0.0 { 0.0 } else { 0.5 }),
            Some(3) => widget["color"] = value(if accent { "" } else { "accent" }),
            Some(_) => removed = Some(index),
            None => {
                if kind == "text" {
                    let item = widget.get("text").and_then(Item::as_str);
                    let mut text = item.unwrap_or_default().to_string();
                    let label = format!("{}. {}", index + 1, t("What it says", "Co říká"));
                    let help = t("%H:%M becomes the time", "%H:%M se změní na čas");
                    if rows.input(ui, &label, help, "", &mut text, false) {
                        widget["text"] = value(text);
                        changed = true;
                    }
                }
                continue;
            }
        }
        changed = true;
    }
    if changed {
        file.save();
    }
    if let Some(index) = removed {
        file.widgets().remove(index);
        file.save();
        ui.memory.again = true;
    }
    let mut labels = vec![t("Choose…", "Vybrat…").to_string()];
    labels.extend(WIDGETS.map(|kind| widget_name(kind).to_string()));
    let mut chosen = 0;
    if rows.select(ui, t("Add a widget", "Přidat widget"), &labels, &mut chosen) && chosen > 0 {
        file.add_widget(WIDGETS[chosen - 1]);
        ui.memory.again = true;
    }
}

fn other_rows(ui: &mut Ui, rows: &mut Rows, file: &mut LockFile) {
    rows.title(ui, t("Everything else", "Vše ostatní"));
    switch(
        ui,
        rows,
        file,
        ("show", "name"),
        t("Your name", "Vaše jméno"),
        true,
    );
    let text = t("Text above it", "Text nad ním");
    let mut greeting = file.string("show", "greeting", "");
    if rows.input(ui, text, "", "", &mut greeting, false) {
        file.set("show", "greeting", greeting);
    }
    let text = t("Keyboard layout", "Rozložení klávesnice");
    switch(ui, rows, file, ("show", "keyboard"), text, true);
    if is_laptop() {
        let text = t("Battery", "Baterie");
        switch(ui, rows, file, ("show", "battery"), text, true);
    }
    let text = t("Sleep, restart, shut down", "Spánek, restart, vypnutí");
    switch(ui, rows, file, ("show", "power"), text, true);
    let text = t(
        "Even more can be changed in",
        "Ještě víc jde změnit v souboru",
    );
    rows.text(ui, &format!("{text} {}", LockFile::path().display()));
}

// Rows for a single setting: its section and name, and the value that it has if
// it isn't in the file.

type Place = (&'static str, &'static str);

/// Tells whether it is on.
fn switch(
    ui: &mut Ui,
    rows: &mut Rows,
    file: &mut LockFile,
    (section, name): Place,
    text: &str,
    usual: bool,
) -> bool {
    let item = file.get(section, name).and_then(Item::as_bool);
    let mut on = item.unwrap_or(usual);
    if rows.switch(ui, text, "", &mut on) {
        file.set(section, name, on);
    }
    on
}

/// `range` is from, to, and the size of a step.
fn slider(
    ui: &mut Ui,
    rows: &mut Rows,
    file: &mut LockFile,
    (section, name): Place,
    text: &str,
    usual: f32,
    (from, to, step): (f32, f32, f32),
) {
    let old = file.number(section, name, usual);
    let mut number = old;
    rows.slider(ui, text, (from, to), step, &mut number);
    if number != old {
        // Without the tail of digits that a short number gets.
        file.set(section, name, (number as f64 * 100.0).round() / 100.0);
    }
}

/// Without a value in the file, it is the first one, or the middle for positions.
/// Returns what is chosen.
fn choice(
    ui: &mut Ui,
    rows: &mut Rows,
    file: &mut LockFile,
    (section, name): Place,
    text: &str,
    choices: &[(&str, &str)],
) -> String {
    let usual = if name == "position" {
        "center"
    } else {
        choices[0].0
    };
    let now = file.string(section, name, usual);
    let mut chosen = choices
        .iter()
        .position(|(value, _)| *value == now)
        .unwrap_or(0);
    let changed = if choices.len() > 3 {
        let labels: Vec<String> = choices.iter().map(|(_, label)| label.to_string()).collect();
        rows.select(ui, text, &labels, &mut chosen)
    } else {
        let labels: Vec<&str> = choices.iter().map(|(_, label)| *label).collect();
        rows.choices(ui, text, "", &labels, &mut chosen)
    };
    let new = choices[chosen].0;
    if changed {
        file.set(section, name, new);
    }
    new.into()
}

/// Also if it was written without a point.
fn number(item: Option<&Item>) -> Option<f64> {
    let whole = item?.as_integer().map(|number| number as f64);
    item?.as_float().or(whole)
}

/// Changes single settings and leaves the others as they are, and the comments.
struct LockFile(Option<DocumentMut>);

impl LockFile {
    fn path() -> PathBuf {
        config_home().join("rusty-lock/config.toml")
    }

    fn load() -> Self {
        LockFile(match fs::read_to_string(Self::path()) {
            Ok(text) => text.parse().ok(),
            Err(err) if err.kind() == ErrorKind::NotFound => Some(DocumentMut::new()),
            // It is there, so it must not be replaced.
            Err(_) => None,
        })
    }

    /// With a mistake in it, better don't touch it.
    fn is_broken(&self) -> bool {
        self.0.is_none()
    }

    fn text(&self) -> String {
        self.0
            .as_ref()
            .map(DocumentMut::to_string)
            .unwrap_or_default()
    }

    fn get(&self, section: &str, name: &str) -> Option<&Item> {
        self.0.as_ref()?.get(section)?.get(name)
    }

    fn string(&self, section: &str, name: &str, usual: &str) -> String {
        let item = self.get(section, name).and_then(Item::as_str);
        item.unwrap_or(usual).into()
    }

    fn number(&self, section: &str, name: &str, usual: f32) -> f32 {
        number(self.get(section, name)).map_or(usual, |number| number as f32)
    }

    fn set(&mut self, section: &str, name: &str, new: impl Into<Value>) {
        let Some(file) = &mut self.0 else { return };
        let section = file
            .entry(section)
            .or_insert_with(|| Item::Table(Table::new()));
        if let Some(section) = section.as_table_like_mut() {
            section.insert(name, value(new));
        }
        self.save();
    }

    /// All of them, no matter how they are written.
    fn widgets(&mut self) -> &mut ArrayOfTables {
        let file = self.0.get_or_insert_default();
        let widgets = file
            .entry("widgets")
            .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
        if !widgets.is_array_of_tables() {
            // Like "widgets = []".
            let tables = std::mem::take(widgets).into_array_of_tables();
            *widgets = Item::ArrayOfTables(tables.unwrap_or_default());
        }
        widgets.as_array_of_tables_mut().expect("it is one now")
    }

    fn add_widget(&mut self, kind: &str) {
        let widgets = self.widgets();
        let mut widget = Table::new();
        widget["kind"] = value(kind);
        // Not all of them on top of each other.
        let place = widgets.len() % 6;
        widget["x"] = value([0.15, 0.85][place % 2]);
        widget["y"] = value([0.2, 0.5, 0.8][place / 2]);
        if kind == "text" {
            widget["text"] = value(t("Hello", "Ahoj"));
        }
        widgets.push(widget);
        self.save();
    }

    fn save(&self) {
        if let Err(err) = write(&Self::path(), &self.text()) {
            eprintln!("Couldn't save the lock screen's settings: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widgets_can_be_written_in_two_ways() {
        for text in [
            "widgets = [{ kind = \"date\", x = 0.5 }]\n[look]\nsize = 1\n",
            "[look]\nsize = 1\n[[widgets]]\nkind = \"date\"\nx = 0.5\n",
            "[look]\nsize = 1\n",
        ] {
            let mut file = LockFile(text.parse().ok());
            let before = file.widgets().len();
            file.widgets().push(Table::new());
            let read: toml::Table = file.text().parse().unwrap();
            assert_eq!(read["widgets"].as_array().unwrap().len(), before + 1);
            assert_eq!(file.number("look", "size", 5.0), 1.0);
        }
    }
}
