// SPDX-License-Identifier: GPL-3.0-only

//! How windows, menus and the lock screen appear and disappear.

use desktop::{
    config::{AnimationStyle, Animations},
    lang::t,
    ui::Ui,
};

use crate::{Settings, rows::Rows};

impl Settings {
    pub fn animations_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let animations = &mut self.config.animations;
        let text = t("Animations", "Animace");
        let help = t(
            "Without them, everything appears right away",
            "Bez nich se vše objeví hned",
        );
        rows.switch(ui, text, help, &mut animations.on);
        if !animations.on {
            return;
        }
        // Slow, normal and fast are easier to choose than a number.
        let text = t("Speed", "Rychlost");
        let shown = format!("{} %", animations.speed);
        let mut speed = animations.speed as f32;
        rows.slider_with(ui, text, (50.0, 250.0), 10.0, &mut speed, &shown);
        animations.speed = speed as u32;

        rows.title(ui, t("Opening and closing", "Otevírání a zavírání"));
        let names = [
            t("Off", "Vypnuto"),
            t("Fade", "Prolnutí"),
            t("Zoom", "Zvětšení"),
            t("Slide", "Posun"),
            t("Bounce", "Odraz"),
        ]
        .map(String::from);
        for (text, style) in [
            (t("Windows", "Okna"), &mut animations.windows),
            (
                t("Start menu and pop-ups", "Nabídka Start a okénka"),
                &mut animations.menus,
            ),
            (t("Lock screen", "Zamykací obrazovka"), &mut animations.lock),
        ] {
            let all = AnimationStyle::ALL;
            let mut chosen = all.iter().position(|other| other == style).unwrap_or(0);
            if rows.select(ui, text, &names, &mut chosen) {
                *style = all[chosen];
            }
        }

        rows.title(ui, t("Windows", "Okna"));
        let text = t("Minimizing", "Minimalizace");
        let help = t("Into the taskbar and back", "Do panelu a zpět");
        rows.switch(ui, text, help, &mut animations.minimize);
        let text = t("Moving", "Přesouvání");
        let help = t(
            "Maximizing, snapping, changing the workspace",
            "Maximalizace, přichycení, změna plochy",
        );
        rows.switch(ui, text, help, &mut animations.move_windows);
        if *animations != Animations::default() {
            let label = t("Reset", "Obnovit");
            if rows.button(ui, t("Original settings", "Původní nastavení"), "", label) {
                *animations = Animations::default();
            }
        }
    }
}
