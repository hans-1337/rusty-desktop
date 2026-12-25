// SPDX-License-Identifier: GPL-3.0-only

//! The page "Devices": mouse, touchpad and the keys of the keyboard.

use std::fs;

use desktop::{lang::t, ui::Ui};

use crate::{Settings, rows::Rows};

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Mouse,
    Touchpad,
    /// The red dot in the keyboard of a ThinkPad.
    Stick,
    Touchscreen,
    Keyboard,
}

pub fn devices() -> Vec<Device> {
    parse(&fs::read_to_string("/proc/bus/input/devices").unwrap_or_default())
}

fn parse(text: &str) -> Vec<Device> {
    let mut devices: Vec<Device> = Vec::new();
    for block in text.split("\n\n") {
        let find = |start: &str| block.lines().find_map(|line| line.strip_prefix(start));
        let Some(name) = find("N: Name=") else {
            continue;
        };
        let name = name.trim_matches('"').to_string();
        let handlers: Vec<&str> = (find("H: Handlers=").unwrap_or_default())
            .split_whitespace()
            .collect();
        // Bits from the kernel's input-event-codes.h.
        let bits = u32::from_str_radix(find("B: PROP=").unwrap_or("0"), 16).unwrap_or(0);
        let bit = |bit: u32| bits & (1 << bit) != 0;
        let kind = if handlers.iter().any(|handler| handler.starts_with("mouse")) {
            match () {
                _ if bit(1) => Kind::Touchscreen,
                _ if bit(5) => Kind::Stick,
                _ if bit(0) => Kind::Touchpad,
                _ => Kind::Mouse,
            }
        } else if handlers.contains(&"sysrq") && handlers.contains(&"leds") {
            Kind::Keyboard
        } else {
            // The lid, the power button and such.
            continue;
        };
        let device = Device { name, kind };
        // Some register several times.
        if !devices.contains(&device) {
            devices.push(device);
        }
    }
    devices.sort_by_key(|device| device.kind);
    devices
}

impl Kind {
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Kind::Mouse => ("mouse", t("Mouse", "Myš")),
            Kind::Touchpad => ("touchpad", t("Touchpad", "Touchpad")),
            Kind::Stick => ("mouse", t("Pointing stick", "Trackpoint")),
            Kind::Touchscreen => ("display", t("Touchscreen", "Dotyková obrazovka")),
            Kind::Keyboard => ("keyboard", t("Keyboard", "Klávesnice")),
        }
    }
}

fn speed(ui: &mut Ui, rows: &mut Rows, text: &str, value: &mut f32) {
    let shown = match (*value * 10.0).round() as i32 {
        0 => t("normal", "běžná").into(),
        steps => format!("{steps:+}"),
    };
    rows.slider_with(ui, text, (-1.0, 1.0), 0.1, value, &shown);
}

impl Settings {
    pub fn devices_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let mouse = &mut self.config.mouse;
        rows.title(ui, t("Mouse and pointing stick", "Myš a trackpoint"));
        speed(ui, rows, t("Speed", "Rychlost"), &mut mouse.speed);
        let acceleration = t("Acceleration", "Zrychlení");
        let help = t(
            "Fast movements go further",
            "Rychlé pohyby posunou ukazatel dál",
        );
        rows.switch(ui, acceleration, help, &mut mouse.acceleration);
        let scroll = t("Scroll speed", "Rychlost posouvání");
        rows.slider(ui, scroll, (0.2, 3.0), 0.1, &mut mouse.scroll_speed);
        let natural = t("Reverse scrolling", "Obrácené posouvání");
        let help_natural = t(
            "The page follows your finger, like on a phone",
            "Stránka jde za prstem jako na telefonu",
        );
        rows.switch(ui, natural, help_natural, &mut mouse.natural_scroll);
        let text = t("Left-handed", "Pro leváky");
        let help_left = t("Swaps the buttons", "Prohodí tlačítka");
        rows.switch(ui, text, help_left, &mut mouse.left_handed);

        rows.title(ui, t("Pointer", "Ukazatel"));
        let mut size = mouse.pointer_size as f32;
        let text = t("Size", "Velikost");
        rows.slider(ui, text, (16.0, 64.0), 4.0, &mut size);
        mouse.pointer_size = size as u32;
        let text = t("Shake to find it", "Najít zatřesením");
        let help_shake = t(
            "It grows while you shake the mouse",
            "Při zatřesení myší se zvětší",
        );
        rows.switch(ui, text, help_shake, &mut mouse.shake_to_find);

        if (self.devices.iter()).any(|device| device.kind == Kind::Touchpad) {
            let touchpad = &mut self.config.touchpad;
            rows.title(ui, "Touchpad");
            // The names of controls have to be different from those above.
            let text = t("Use the touchpad", "Používat touchpad");
            rows.switch(ui, text, "", &mut touchpad.enabled);
            if touchpad.enabled {
                let text = t(
                    "Off while a mouse is connected",
                    "Vypnout při připojené myši",
                );
                rows.switch(ui, text, "", &mut touchpad.off_with_mouse);
                let text = t("Off while typing", "Vypnout při psaní");
                rows.switch(ui, text, "", &mut touchpad.off_while_typing);
                let text = t("Pointer speed", "Rychlost ukazatele");
                speed(ui, rows, text, &mut touchpad.speed);
                let text = t("Pointer acceleration", "Zrychlení ukazatele");
                rows.switch(ui, text, help, &mut touchpad.acceleration);
                let text = t("Two-finger scroll speed", "Rychlost posouvání dvěma prsty");
                rows.slider(ui, text, (0.2, 3.0), 0.1, &mut touchpad.scroll_speed);
                let text = t("Natural scrolling", "Přirozené posouvání");
                rows.switch(ui, text, help_natural, &mut touchpad.natural_scroll);
                let text = t("Tap to click", "Klepnutí jako kliknutí");
                rows.switch(ui, text, "", &mut touchpad.tap);
                let mut corner = !touchpad.two_finger_click as usize;
                let labels = [
                    t("Two fingers", "Dva prsty"),
                    t("Right corner", "Pravý roh"),
                ];
                let text = t("Right click", "Pravé kliknutí");
                if rows.choices(ui, text, "", &labels, &mut corner) {
                    touchpad.two_finger_click = corner == 0;
                }
            }
        }

        let keyboard = &mut self.config.keyboard;
        rows.title(ui, t("Keyboard", "Klávesnice"));
        let mut delay = keyboard.repeat_delay as f32;
        let shown = format!("{delay:.0} ms");
        let text = t("Repeat keys after", "Opakovat klávesy po");
        rows.slider_with(ui, text, (150.0, 1000.0), 50.0, &mut delay, &shown);
        keyboard.repeat_delay = delay as u32;
        let mut rate = keyboard.repeat_rate as f32;
        let shown = format!("{rate:.0} / s");
        let text = t("Repeat speed", "Rychlost opakování");
        rows.slider_with(ui, text, (5.0, 60.0), 1.0, &mut rate, &shown);
        keyboard.repeat_rate = rate as u32;
        let text = t("Num Lock at the start", "Num Lock po spuštění");
        rows.switch(ui, text, "", &mut keyboard.num_lock);

        rows.title(ui, t("Connected", "Připojeno"));
        for device in &self.devices {
            let (icon, kind) = device.kind.label();
            rows.line(ui, &device.name, icon, kind);
        }
        if rows.line(ui, "Bluetooth", "bluetooth", "›").left() {
            self.open_page(crate::pages::Page::Bluetooth);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_devices() {
        let block = |name: &str, handlers: &str, bits: &str| {
            format!("I: Bus=0011\nN: Name=\"{name}\"\nH: Handlers={handlers} \nB: PROP={bits}\n\n")
        };
        let text = block("Lid Switch", "event1", "0")
            + &block("AT keyboard", "sysrq kbd leds event3", "0")
            + &block("ThinkPad Extra Buttons", "rfkill kbd event7", "0")
            + &block("TrackPoint", "mouse2 event9", "21")
            + &block("Synaptics", "mouse1 event8", "5")
            + &block("ELAN Touchscreen", "mouse0 event5", "2")
            + &block("USB Mouse", "mouse3 event20", "0")
            + &block("USB Mouse", "mouse4 event21", "0");
        let kinds: Vec<_> = parse(&text).iter().map(|device| device.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Mouse,
                Kind::Touchpad,
                Kind::Stick,
                Kind::Touchscreen,
                Kind::Keyboard
            ]
        );
    }
}
