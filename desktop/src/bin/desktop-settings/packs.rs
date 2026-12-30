// SPDX-License-Identifier: GPL-3.0-only

//! The page for icon themes, mouse pointers and fonts.

use std::{path::PathBuf, thread};

use desktop::{
    canvas::Rect,
    files::{file_name, move_to_trash},
    lang::t,
    packs::{self, Kind, Pack},
    ui::{Align, TEXT, Ui},
};

use crate::{Loaded, Settings, look::full_path, rows::Rows};

/// The size of the pictures on a tile.
const PICTURE: f32 = 24.0;
const TILE: (f32, f32) = (176.0, 78.0);
const GAP: f32 = 10.0;

#[derive(Default)]
pub struct Packs {
    list: Option<Vec<Pack>>,
    fonts: Vec<String>,
    /// Files in the folder for downloads that could be packs.
    downloads: Vec<PathBuf>,
    /// What was installed a moment ago.
    news: Option<String>,
}

impl Packs {
    pub fn loaded(&mut self, list: Vec<Pack>, fonts: Vec<String>, downloads: Vec<PathBuf>) {
        (self.list, self.fonts, self.downloads) = (Some(list), fonts, downloads);
    }
}

impl Settings {
    pub fn read_packs(&self) {
        let sender = self.sender.clone();
        thread::spawn(move || {
            let _ = sender.send(Loaded::Packs(
                packs::read(),
                packs::fonts(),
                packs::downloads(),
            ));
        });
    }

    pub fn pack_installed(&mut self, result: Result<Vec<String>, String>) {
        self.status.busy = None;
        match result {
            Ok(names) => {
                let text = t("Installed:", "Nainstalováno:");
                self.packs.news = Some(format!("{text} {}", names.join(", ")));
                self.status.error = None;
                self.read_packs();
            }
            Err(err) => self.status.error = Some(err),
        }
    }

    fn install_pack(&mut self, file: PathBuf) {
        self.packs.news = None;
        self.status.error = None;
        self.status.busy = Some(t("Installing…", "Instaluji…").into());
        let sender = self.sender.clone();
        thread::spawn(move || sender.send(Loaded::Installed(packs::install(&file))));
    }

    pub fn packs_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        if let Some(news) = &self.packs.news {
            rows.text(ui, news);
        }
        let Some(list) = self.packs.list.take() else {
            return rows.text(ui, t("One moment…", "Okamžik…"));
        };
        let look = &mut self.config.look;
        // One folder can have both, so neither may be in use.
        let in_use = [look.icon_theme.clone(), look.pointer_theme.clone()];
        rows.title(ui, t("App icons", "Ikony aplikací"));
        let mut removed = tiles(ui, rows, &list, Kind::Icons, &mut look.icon_theme, &in_use);
        rows.title(ui, t("Mouse pointer", "Ukazatel myši"));
        removed = removed.or(tiles(
            ui,
            rows,
            &list,
            Kind::Pointer,
            &mut look.pointer_theme,
            &in_use,
        ));
        let mut size = self.config.mouse.pointer_size as f32;
        let text = t("Size of the pointer", "Velikost ukazatele");
        rows.slider(ui, text, (16.0, 64.0), 4.0, &mut size);
        self.config.mouse.pointer_size = size as u32;
        if let Some(path) = removed {
            // It can be taken back from there.
            match move_to_trash(&path) {
                Ok(_) => {
                    let text = t("Moved to the trash:", "Přesunuto do koše:");
                    self.packs.news = Some(format!("{text} {}", file_name(&path)));
                }
                Err(err) => self.status.error = Some(err.to_string()),
            }
            self.read_packs();
        }
        self.packs.list = Some(list);

        rows.title(ui, t("Font", "Písmo"));
        rows.value(ui, t("In use", "Používá se"), &self.config.look.font);
        let fonts: Vec<(String, String)> = (self.packs.fonts.iter())
            .map(|name| (name.clone(), name.clone()))
            .collect();
        let hint = t(
            "Choose another font: type its name",
            "Vybrat jiné písmo: napište jeho název",
        );
        if let Some(font) = rows.search(ui, &mut self.texts.search, hint, &fonts) {
            self.config.look.font = font;
        }
        self.add_pack(ui, rows);
    }

    fn add_pack(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.title(ui, t("Add more", "Přidat další"));
        let text = t(
            "Download a pack or a font, and it shows up here. There are thousands on \
             store.kde.org, gnome-look.org and fonts.google.com.",
            "Stáhněte si balíček nebo písmo a objeví se tady. Tisíce jich jsou na store.kde.org, \
             gnome-look.org a fonts.google.com.",
        );
        rows.text(ui, text);
        let free = self.status.busy.is_none();
        let mut file = None;
        for path in &self.packs.downloads {
            let help = t("In your downloads", "Ve vašich stažených souborech");
            let label = t("Install", "Nainstalovat");
            if rows.button(ui, &file_name(path), help, label) {
                file = Some(path.clone());
            }
        }
        let text = t("Another file", "Jiný soubor");
        let help = t(
            "Press Enter to install it",
            "Nainstalujete ho klávesou Enter",
        );
        if rows.field(ui, text, help, "~/icons.zip", &mut self.texts.pack) {
            file = Some(full_path(&self.texts.pack));
        }
        if let Some(file) = file.filter(|_| free) {
            self.texts.pack.clear();
            self.install_pack(file);
            ui.memory.again = true;
        }
    }
}

/// Pictures to choose from. Returns the folder of one that should be removed.
fn tiles(
    ui: &mut Ui,
    rows: &mut Rows,
    list: &[Pack],
    kind: Kind,
    chosen: &mut String,
    in_use: &[String],
) -> Option<PathBuf> {
    let list: Vec<&Pack> = list.iter().filter(|pack| pack.kind == kind).collect();
    if list.is_empty() {
        rows.text(ui, t("None is installed", "Žádné nejsou nainstalované"));
        return None;
    }
    let mut removed = None;
    let columns = ((rows.width + GAP) / (TILE.0 + GAP)).floor().max(1.0);
    let width = (rows.width - (columns - 1.0) * GAP) / columns;
    for (index, pack) in list.iter().enumerate() {
        let (column, row) = (index % columns as usize, index / columns as usize);
        let x = rows.x + column as f32 * (width + GAP);
        let tile = Rect::new(x, rows.y + row as f32 * (TILE.1 + GAP), width, TILE.1);
        let response = ui.touch(("pack", kind, &pack.id), tile);
        let round = ui.theme.corners.max(4.0);
        ui.fill(tile, round, ui.theme.card);
        ui.highlight(tile, round, response);
        let used = *chosen == pack.id;
        match used {
            true => ui.ring(tile, round, 2.0, ui.theme.accent),
            false => ui.outline(tile, round, ui.theme.border),
        }
        let mut x = tile.x + 12.0;
        for sample in &pack.samples {
            let place = Rect::new(x, tile.y + 12.0, PICTURE, PICTURE);
            ui.photo(place, sample.as_ref());
            x += PICTURE + 6.0;
        }
        let label = Rect::new(tile.x + 12.0, tile.bottom() - 34.0, tile.w - 24.0, 26.0);
        ui.text(label, Align::Left, ui.style(TEXT), &pack.name);
        if response.left() {
            chosen.clone_from(&pack.id);
        }
        // The system's own ones can't be removed, and the one in use shouldn't.
        if let Some(path) = pack
            .own
            .as_ref()
            .filter(|_| !used && !in_use.contains(&pack.id))
        {
            let cross = Rect::new(tile.right() - 30.0, tile.y + 6.0, 24.0, 24.0);
            if ui.icon_button(("remove pack", &pack.id), cross, "close") {
                removed = Some(path.clone());
            }
        }
    }
    let lines = list.len().div_ceil(columns as usize) as f32;
    rows.y += lines * (TILE.1 + GAP) + 4.0;
    removed
}
