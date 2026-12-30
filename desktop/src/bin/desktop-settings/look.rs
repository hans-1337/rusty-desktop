// SPDX-License-Identifier: GPL-3.0-only

//! The page for colors and fonts.

use std::{env, path::PathBuf};

use desktop::{
    canvas::Rect,
    lang::t,
    theme::{ACCENTS, parse},
    ui::Ui,
};

use crate::{Settings, pages::Page, rows::Rows};

impl Settings {
    pub fn look_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.title(ui, t("Colors", "Barvy"));
        let look = &mut self.config.look;
        let mut mode = !look.dark as usize;
        let labels = [t("Dark", "Tmavý"), t("Light", "Světlý")];
        let text = t("Mode", "Režim");
        if rows.choices(ui, text, "", &labels, &mut mode) {
            look.dark = mode == 0;
        }
        let row = rows.row(ui, t("Accent color", "Barva zvýraznění"), "", 392.0);
        // In a narrow window, the field needs the place of the last ones.
        let room = ((row.w - 104.0 - 6.0) / 28.0).max(0.0) as usize;
        for (index, accent) in ACCENTS.iter().take(room).enumerate() {
            let place = Rect::new(
                row.x + index as f32 * 28.0,
                row.middle().1 - 11.0,
                22.0,
                22.0,
            );
            if color(ui, ("accent", index), place, accent, look.accent == *accent) {
                look.accent = accent.to_string();
                self.texts.accent = look.accent.clone();
            }
        }
        let field = Rect::new(row.right() - 104.0, row.middle().1 - 15.0, 104.0, 30.0);
        let changed = ui.field(
            "accent text",
            field,
            &mut self.texts.accent,
            "#4cc2ff",
            false,
            false,
        );
        if changed && parse(&self.texts.accent).is_some() {
            look.accent = self.texts.accent.clone();
        }

        rows.title(ui, t("Style", "Styl"));
        let text = t("Round corners", "Zaoblené rohy");
        rows.slider(ui, text, (0.0, 20.0), 1.0, &mut look.corners);
        let text = t("Icons, pointer and fonts", "Ikony, ukazatel a písma");
        if rows.button(ui, text, "", t("Choose", "Vybrat")) {
            self.open_page(Page::Packs);
        }
        let text = t("Dark mode in the evening", "Večer tmavý režim");
        if rows.button(ui, text, "", t("Set up", "Nastavit")) {
            self.open_page(Page::Evening);
        }
    }
}

/// Replaces "~" by the home folder.
pub fn full_path(path: &str) -> PathBuf {
    match (path.trim().strip_prefix("~/"), env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => path.trim().into(),
    }
}

/// A round button with a color.
pub fn color(ui: &mut Ui, name: (&str, usize), area: Rect, code: &str, selected: bool) -> bool {
    let response = ui.touch(name, area);
    let radius = area.w / 2.0;
    ui.fill(area, radius, parse(code).unwrap_or([0; 4]));
    if selected {
        ui.ring(area.inset(-3.0), radius + 3.0, 2.0, ui.theme.text);
    } else if response.hovered {
        ui.ring(area.inset(-3.0), radius + 3.0, 1.0, ui.theme.text_dim);
    } else {
        ui.outline(area, radius, ui.theme.border);
    }
    response.left()
}
