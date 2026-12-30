// SPDX-License-Identifier: GPL-3.0-only

//! The page for pictures of the screen.

use desktop::{
    files,
    lang::t,
    modules::Module,
    ui::{Ui, id},
};

use crate::{Settings, look::full_path, rows::Rows};

impl Settings {
    pub fn screenshot_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        if self.is_replaced(ui, rows, Module::Screenshot) {
            return;
        }
        let keys = [
            (
                t("Choose what to take", "Vybrat, co vyfotit"),
                "Print, Win+Shift+S",
            ),
            (t("The window in use", "Používané okno"), "Alt+Print"),
            (t("The whole screen", "Celá obrazovka"), "Win+Print"),
        ];
        for (text, keys) in keys {
            rows.value(ui, text, keys);
        }
        let text = t(
            "While choosing, A, W and S switch between an area, a window and the screen, and Esc \
             closes it. The picture is always copied, so you can paste it anywhere.",
            "Při výběru klávesy A, W a S přepínají oblast, okno a obrazovku a Esc výběr zavře. \
             Snímek se vždy zkopíruje, takže ho můžete kamkoli vložit.",
        );
        rows.text(ui, text);

        let settings = &mut self.config.screenshot;
        let text = t("Also save it as a file", "Uložit i jako soubor");
        rows.switch(ui, text, "", &mut settings.save);
        if settings.save {
            let key = id("screenshot folder");
            let saved = settings.folder().to_string_lossy().to_string();
            let mut folder = self.app_texts.get(&key).cloned().unwrap_or(saved);
            let text = t("Folder", "Složka");
            let help = t("Press Enter to use it", "Potvrďte klávesou Enter");
            if rows.field(ui, text, help, "~/Pictures/Screenshots", &mut folder) {
                let full = full_path(&folder);
                let full = full.to_string_lossy();
                let usual = files::pictures_folder().join("Screenshots");
                settings.folder = match folder.trim() {
                    "" => String::new(),
                    _ if full == usual.to_string_lossy() => String::new(),
                    _ => full.into(),
                };
                folder = settings.folder().to_string_lossy().into();
                ui.memory.again = true;
            }
            self.app_texts.insert(key, folder);
        }
        let text = t("With the mouse pointer", "I s ukazatelem myši");
        rows.switch(ui, text, "", &mut self.config.screenshot.pointer);
    }

    pub fn clipboard_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let copied = &mut self.config.copied;
        let text = t("Remember copied texts", "Pamatovat si zkopírované texty");
        let help = t("Win+V shows them", "Ukáže je Win+V");
        rows.switch(ui, text, help, &mut copied.on);
        if copied.on {
            let mut keep = copied.keep as f32;
            let shown = copied.keep.to_string();
            let text = t("How many", "Kolik jich");
            rows.slider_with(ui, text, (5.0, 100.0), 5.0, &mut keep, &shown);
            copied.keep = keep as usize;
        }
        let text = t(
            "They are never saved to the disk and are gone after you log out. Passwords from \
             password managers aren't kept, if the manager marks them.",
            "Nikdy se neukládají na disk a po odhlášení zmizí. Hesla ze správců hesel se \
             nepamatují, pokud je správce označí.",
        );
        rows.text(ui, text);
    }
}
