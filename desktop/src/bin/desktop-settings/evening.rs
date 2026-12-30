// SPDX-License-Identifier: GPL-3.0-only

//! The page for warmer colors and dark mode in the evening.

use desktop::{
    config::NightLight,
    evening::parse_time,
    lang::t,
    ui::{Ui, id},
};

use crate::{Settings, rows::Rows};

impl Settings {
    pub fn evening_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let text = t(
            "Warmer colors have less blue light, which is easier on the eyes at night.",
            "Teplejší barvy mají méně modrého světla, takže jsou večer příjemnější pro oči.",
        );
        rows.text(ui, text);
        let evening = &mut self.config.evening;
        let choices = [NightLight::Off, NightLight::Evening, NightLight::Always];
        let labels = [
            t("Off", "Vypnuto"),
            t("In the evening", "Večer"),
            t("Always", "Pořád"),
        ];
        let mut chosen = (choices.iter())
            .position(|choice| *choice == evening.night_light)
            .unwrap_or(0);
        let text = t("Night light", "Noční světlo");
        if rows.choices(ui, text, "", &labels, &mut chosen) {
            evening.night_light = choices[chosen];
        }
        if evening.night_light != NightLight::Off {
            let mut strength = evening.strength as f32;
            let shown = format!("{} %", evening.strength);
            let text = t("Warmth", "Teplota barev");
            rows.slider_with(ui, text, (10.0, 100.0), 5.0, &mut strength, &shown);
            evening.strength = strength as u32;
        }
        let text = t("Dark mode in the evening", "Večer tmavý režim");
        let help = t("And light mode during the day", "A přes den světlý režim");
        rows.switch(ui, text, help, &mut evening.dark_mode);

        if evening.night_light != NightLight::Evening && !evening.dark_mode {
            return;
        }
        rows.title(ui, t("The evening", "Večer"));
        let mut wrong = false;
        for (name, text, hint, time) in [
            (
                "from",
                t("Starts at", "Začíná v"),
                "20:00",
                &mut evening.from,
            ),
            ("to", t("Ends at", "Končí v"), "7:00", &mut evening.to),
        ] {
            let key = id(("evening", name));
            let mut typed = self.app_texts.remove(&key).unwrap_or_else(|| time.clone());
            if rows.input(ui, text, "", hint, &mut typed, false) && parse_time(&typed).is_some() {
                *time = typed.trim().into();
            }
            wrong |= parse_time(&typed).is_none();
            self.app_texts.insert(key, typed);
        }
        if wrong {
            let text = t(
                "Please write the time like 20:30.",
                "Napište prosím čas třeba jako 20:30.",
            );
            rows.problem(ui, text);
        } else if evening.from == evening.to {
            let text = t(
                "The start and the end are the same, so there is no evening.",
                "Začátek a konec jsou stejné, takže žádný večer není.",
            );
            rows.problem(ui, text);
        }
    }
}
