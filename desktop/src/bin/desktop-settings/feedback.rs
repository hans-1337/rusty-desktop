// SPDX-License-Identifier: GPL-3.0-only

//! The page for what is shown and played when the volume and such change.

use desktop::{
    config::{Cue, Feedback, OsdPlace},
    lang::t,
    sounds,
    system::power::is_laptop,
    ui::Ui,
};

use crate::{Settings, look::full_path, rows::Rows};

impl Settings {
    pub fn feedback_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let text = t(
            "Keys for the volume, the brightness and so on show a small pop-up, and can play a \
             short sound.",
            "Klávesy pro hlasitost, jas a podobně ukážou malé okénko a umí přehrát krátký zvuk.",
        );
        rows.text(ui, text);
        let feedback = &mut self.config.feedback;
        let places = [OsdPlace::Top, OsdPlace::Center, OsdPlace::Bottom];
        let mut chosen = (places.iter())
            .position(|place| *place == feedback.place)
            .unwrap_or(2);
        let labels = [
            t("Top", "Nahoře"),
            t("Middle", "Uprostřed"),
            t("Bottom", "Dole"),
        ];
        let text = t("Where the pop-up is", "Kde se okénko ukáže");
        if rows.choices(ui, text, "", &labels, &mut chosen) {
            feedback.place = places[chosen];
        }
        let text = t("How long it stays", "Jak dlouho zůstane");
        let shown = format!("{:.1} s", feedback.seconds);
        rows.slider_with(ui, text, (0.5, 5.0), 0.5, &mut feedback.seconds, &shown);
        let text = t("Loudness of the sounds", "Hlasitost zvuků");
        rows.slider(ui, text, (0.0, 1.0), 0.05, &mut feedback.loudness);
        let text = t(
            "Also for sliders and the mouse wheel",
            "I pro posuvníky a kolečko myši",
        );
        let help = t(
            "When you change the volume on the taskbar or in Settings",
            "Když měníte hlasitost na panelu nebo v Nastavení",
        );
        rows.switch(ui, text, help, &mut feedback.on_taskbar);

        type Get = fn(&mut Feedback) -> &mut Cue;
        let kinds: [(&'static str, Get); 5] = [
            (t("Volume", "Hlasitost"), |all| &mut all.volume),
            (t("Mute the sound", "Ztlumení zvuku"), |all| &mut all.mute),
            (t("Microphone", "Mikrofon"), |all| &mut all.microphone),
            (t("Screen brightness", "Jas obrazovky"), |all| {
                &mut all.brightness
            }),
            (t("Keyboard light", "Podsvícení klávesnice"), |all| {
                &mut all.keyboard_light
            }),
        ];
        // Screens of desktop computers have their own buttons.
        let count = if is_laptop() { 5 } else { 3 };
        for (title, get) in kinds.into_iter().take(count) {
            rows.title(ui, title);
            // Names of controls have to differ, but not what stands there.
            rows.group = title;
            let old = get(&mut self.config.feedback).clone();
            let mut cue = old.clone();
            rows.switch(
                ui,
                t("Show the pop-up", "Ukázat okénko"),
                "",
                &mut cue.popup,
            );
            self.sound_row(ui, rows, title, &mut cue);
            rows.group = "";
            if cue.sound != old.sound {
                let loudness = self.config.feedback.loudness;
                self.system.sounds.play(&cue.sound, loudness.max(0.2));
            }
            *get(&mut self.config.feedback) = cue;
        }
    }

    fn sound_row(&mut self, ui: &mut Ui, rows: &mut Rows, title: &'static str, cue: &mut Cue) {
        let own = cue.sound != "off" && !sounds::NAMES.contains(&cue.sound.as_str());
        let mut labels = vec![t("No sound", "Bez zvuku").to_string()];
        labels.extend(sounds::NAMES.map(|name| sounds::label(name).to_string()));
        labels.push(t("Your own…", "Vlastní…").into());
        let last = labels.len() - 1;
        let open = own || ui.flag(("own sound", title));
        let mut chosen = match (sounds::NAMES.iter()).position(|name| *name == cue.sound) {
            _ if open => last,
            Some(index) => index + 1,
            None => 0,
        };
        if rows.select(ui, t("Sound", "Zvuk"), &labels, &mut chosen) {
            ui.set_flag(("own sound", title), chosen == last);
            match chosen {
                0 => cue.sound = "off".into(),
                index if index == last => {}
                index => cue.sound = sounds::NAMES[index - 1].into(),
            }
        }
        if !open {
            return;
        }
        let key = desktop::ui::id(("own sound", title));
        let saved = if own {
            cue.sound.clone()
        } else {
            String::new()
        };
        let mut path = self.app_texts.get(&key).cloned().unwrap_or(saved);
        let text = t("Sound file", "Soubor se zvukem");
        let help = t(
            "WAV, OGG, FLAC or MP3. Press Enter to use it.",
            "WAV, OGG, FLAC nebo MP3. Potvrďte klávesou Enter.",
        );
        let hint = "/home/…/sound.wav";
        if rows.field(ui, text, help, hint, &mut path) {
            let full = full_path(&path);
            match full.is_file() {
                true => {
                    cue.sound = full.to_string_lossy().into();
                    self.status.error = None;
                }
                false => {
                    let text = t("There is no such file:", "Takový soubor neexistuje:");
                    self.status.error = Some(format!("{text} {path}"));
                }
            }
            ui.memory.again = true;
        }
        self.app_texts.insert(key, path);
        if self.status.error.is_some() {
            rows.message(ui, &self.status);
        }
    }
}
