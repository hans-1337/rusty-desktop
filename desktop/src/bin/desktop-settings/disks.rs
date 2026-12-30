// SPDX-License-Identifier: GPL-3.0-only

//! The page for disks: what takes space, and USB sticks.

use std::{path::PathBuf, thread};

use desktop::{
    files,
    lang::t,
    system::{
        disks::{self, Disk, Format, Part, clean_label},
        hardware::size,
    },
    ui::{Kind, Ui},
};

use crate::{Loaded, Settings, rows::Rows};

/// How many folders are shown.
const LARGEST: usize = 8;

#[derive(Default)]
pub struct Disks {
    list: Option<Vec<Disk>>,
    /// `None` until everything is counted.
    largest: Option<Vec<(PathBuf, u64)>>,
    /// This takes long, so there is only one at a time.
    counting: bool,
    /// The drive that will be erased, once the user says so again.
    pub erasing: Option<Disk>,
    format: usize,
    formats: Vec<Format>,
}

impl Disks {
    pub fn counted(&mut self, largest: Vec<(PathBuf, u64)>) {
        self.largest = Some(largest);
        self.counting = false;
    }

    pub fn loaded(&mut self, disks: Vec<Disk>) {
        self.list = Some(disks);
        self.formats = Format::possible();
    }
}

enum Wanted {
    Open(Part),
    Eject(Disk),
    Erase(Disk),
}

impl Settings {
    pub fn read_disks(&self) {
        let sender = self.sender.clone();
        thread::spawn(move || sender.send(Loaded::Disks(disks::read())));
    }

    pub fn read_largest(&mut self) {
        if std::mem::replace(&mut self.disks.counting, true) {
            return;
        }
        let sender = self.sender.clone();
        let home = std::env::home_dir().unwrap_or_default();
        thread::spawn(move || sender.send(Loaded::Largest(disks::largest(&home, LARGEST))));
    }

    pub fn disks_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let Some(disks) = self.disks.list.clone() else {
            return rows.text(ui, t("One moment…", "Okamžik…"));
        };
        let mut wanted = None;
        for disk in &disks {
            let name = match (disk.model.as_str(), disk.removable) {
                ("", true) => t("USB drive", "USB disk"),
                ("", false) => t("Disk", "Disk"),
                (model, _) => model,
            };
            rows.thing = format!("{} {}", disk.path, disk.serial);
            rows.title(ui, &format!("{name}, {}", size(disk.size as f32)));
            for part in &disk.parts {
                if one_part(ui, rows, part, disk.removable) {
                    wanted = Some(Wanted::Open(part.clone()));
                }
            }
            if !disk.removable {
                continue;
            }
            let buttons = [
                (t("Erase…", "Smazat…"), Kind::Normal),
                (t("Eject", "Vysunout"), Kind::Accent),
            ];
            let text = t("Before you unplug it", "Než ho odpojíte");
            match rows.buttons(ui, text, &buttons) {
                Some(0) => wanted = Some(Wanted::Erase(disk.clone())),
                Some(_) => wanted = Some(Wanted::Eject(disk.clone())),
                None => {}
            }
            if self
                .disks
                .erasing
                .as_ref()
                .is_some_and(|it| it.is_same(disk))
            {
                self.erase(ui, rows, disk);
            }
        }
        rows.thing.clear();
        let text = t("Plugged something in?", "Něco jste připojili?");
        rows.close(ui);
        if rows.button(ui, text, "", t("Look again", "Hledat znovu")) {
            self.read_disks();
        }
        match wanted.filter(|_| self.status.busy.is_none()) {
            Some(Wanted::Open(part)) if part.folder.is_empty() => {
                self.change(t("Opening…", "Otevírám…"), move || {
                    disks::mount(&part.path)
                });
            }
            Some(Wanted::Open(part)) => {
                files::open_folder(part.folder.as_ref(), &self.config.modules);
            }
            Some(Wanted::Eject(disk)) => {
                let text = t(
                    "Saving everything, don't unplug it yet…",
                    "Ukládám vše, zatím ho neodpojujte…",
                );
                self.change(text, move || disks::eject(&disk));
            }
            Some(Wanted::Erase(disk)) => {
                self.disks.erasing = Some(disk);
                self.texts.label.clear();
            }
            None => return self.largest(ui, rows),
        }
        ui.memory.again = true;
        self.largest(ui, rows);
    }

    /// Asks once more, and says what will be lost.
    fn erase(&mut self, ui: &mut Ui, rows: &mut Rows, disk: &Disk) {
        if self.disks.formats.is_empty() {
            let text = t(
                "Please install exfatprogs or dosfstools first.",
                "Nejdříve prosím nainstalujte exfatprogs nebo dosfstools.",
            );
            return rows.problem(ui, text);
        }
        let formats = self.disks.formats.clone();
        let names: Vec<&str> = formats.iter().map(|format| format.name()).collect();
        let chosen = &mut self.disks.format;
        *chosen = (*chosen).min(formats.len() - 1);
        let help = formats[*chosen].help();
        rows.choices(ui, t("Format", "Formát"), help, &names, chosen);
        let format = formats[*chosen];
        let text = t("Name", "Název");
        rows.input(ui, text, "", "USB", &mut self.texts.label, false);
        rows.close(ui);
        let names: Vec<String> = (disk.parts.iter())
            .map(|part| match part.used {
                Some((used, _)) => format!("{} ({})", part.name(), size(used as f32)),
                None => part.name(),
            })
            .collect();
        let text = t(
            "All files on this drive will be gone for good:",
            "Všechny soubory na tomto disku budou nenávratně pryč:",
        );
        rows.problem(ui, &format!("{text} {}", names.join(", ")));
        let buttons = [
            (t("Cancel", "Zrušit"), Kind::Accent),
            (t("Erase everything", "Smazat vše"), Kind::Normal),
        ];
        match rows.buttons(ui, t("Are you sure?", "Opravdu?"), &buttons) {
            Some(0) => self.disks.erasing = None,
            Some(_) if self.status.busy.is_none() => {
                let (disk, label) = (disk.clone(), clean_label(&self.texts.label, format));
                let text = t(
                    "Erasing, don't unplug it yet…",
                    "Mažu, zatím ho neodpojujte…",
                );
                self.change(text, move || disks::format(&disk, format, &label));
            }
            _ => return,
        }
        ui.memory.again = true;
    }

    fn largest(&self, ui: &mut Ui, rows: &mut Rows) {
        rows.title(
            ui,
            t(
                "What takes space in your folder",
                "Co zabírá místo ve vaší složce",
            ),
        );
        let Some(largest) = &self.disks.largest else {
            return rows.text(ui, t("Counting…", "Počítám…"));
        };
        let most = largest.first().map_or(1, |(_, size)| *size).max(1);
        for (path, bytes) in largest.iter().filter(|(_, bytes)| *bytes > 1_000_000) {
            let name = files::file_name(path);
            let help = match name.as_str() {
                ".cache" => t(
                    "Copies that apps make again when needed",
                    "Kopie, které si aplikace v případě potřeby vytvoří znovu",
                ),
                ".local" => t("Data of apps, and the trash", "Data aplikací a koš"),
                ".cargo" | ".rustup" => t("Building Rust programs", "Sestavování programů v Rustu"),
                _ => "",
            };
            let icon = if path.is_dir() { "folder" } else { "file" };
            let share = *bytes as f32 / most as f32;
            if rows.used(ui, icon, (&name, help), share, &size(*bytes as f32)) && path.is_dir() {
                files::open_folder(path, &self.config.modules);
            }
        }
    }
}

/// Returns true if it should be opened.
fn one_part(ui: &mut Ui, rows: &mut Rows, part: &Part, removable: bool) -> bool {
    let name = part.name();
    let help = match part.format.as_str() {
        "" => t("Empty", "Prázdný"),
        "crypto_LUKS" => t("Encrypted", "Šifrovaný"),
        format => format,
    };
    if let Some((used, all)) = part.used {
        let share = used as f32 / all.max(1) as f32;
        let text = format!("{} / {}", size(used as f32), size(all as f32));
        return rows.used(ui, "disk", (&name, help), share, &text);
    }
    if removable && part.can_open() {
        return rows.button(ui, &name, help, t("Open", "Otevřít"));
    }
    rows.value(ui, &name, &size(part.size as f32));
    false
}
