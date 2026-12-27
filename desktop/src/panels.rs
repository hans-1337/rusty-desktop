// SPDX-License-Identifier: GPL-3.0-only

//! Sound, Wi-Fi, Bluetooth and battery. The pop-ups of the taskbar and the pages of the
//! Settings app show the same controls.
//!
//! Every function draws from `y` down and returns where it ended.

use std::hash::Hash;

use crate::{
    canvas::Rect,
    lang::{self, t},
    system::{
        Status, System,
        audio::Which,
        bluetooth::Device,
        power::{Battery, Cell, ChargeLimit, Profiles},
    },
    theme::Color,
    ui::{Align, Kind, SMALL, TEXT, Ui},
};

const GOOD: Color = [0x3f, 0xb9, 0x50, 0xff];
const MEDIUM: Color = [0xf0, 0xa0, 0x30, 0xff];
pub const BAD: Color = [0xe7, 0x48, 0x56, 0xff];

/// Where to draw.
#[derive(Clone, Copy)]
pub struct Place {
    pub x: f32,
    pub width: f32,
}

impl Place {
    fn row(&self, y: f32, height: f32) -> Rect {
        Rect::new(self.x, y, self.width, height)
    }
}

pub fn volume_icon(volume: f32, muted: bool) -> &'static str {
    match volume {
        _ if muted => "volume-off",
        0.0..0.005 => "volume-off",
        0.0..0.5 => "volume-low",
        _ => "volume",
    }
}

pub fn microphone_icon(muted: bool) -> &'static str {
    if muted {
        "microphone-off"
    } else {
        "microphone"
    }
}

pub fn sound(
    ui: &mut Ui,
    place: Place,
    mut y: f32,
    which: Which,
    status: &mut Status,
    system: &System,
) -> f32 {
    let side = status.audio.side(which);
    let title = match which {
        Which::Speaker => t("Volume", "Hlasitost"),
        Which::Microphone => t("Microphone", "Mikrofon"),
    };
    ui.text(place.row(y, 24.0), Align::Left, ui.bold(TEXT), title);
    y += 26.0;
    if side.devices.is_empty() {
        let text = t("No device found", "Nebylo nalezeno žádné zařízení");
        ui.text(place.row(y, 24.0), Align::Left, ui.dim(TEXT), text);
        return y + 30.0;
    }

    let icon = match which {
        Which::Speaker => volume_icon(side.volume, side.muted),
        Which::Microphone => microphone_icon(side.muted),
    };
    if ui.icon_button(
        (which, "mute"),
        Rect::new(place.x - 6.0, y, 32.0, 32.0),
        icon,
    ) {
        side.muted = !side.muted;
        system.set_muted(which, side.muted);
    }
    let bar = Rect::new(place.x + 32.0, y, place.width - 76.0, 32.0);
    let mut volume = side.volume.min(1.0);
    if ui.slider((which, "volume"), bar, &mut volume) {
        side.volume = volume;
        system.set_volume(which, volume);
        if side.muted {
            side.muted = false;
            system.set_muted(which, false);
        }
        if status.feedback.on_taskbar && which == Which::Speaker {
            let feedback = &status.feedback;
            system
                .sounds
                .play(&feedback.volume.sound, feedback.loudness);
        }
    }
    let percent = format!("{}", (side.volume * 100.0).round());
    ui.text(place.row(y, 32.0), Align::Right, ui.style(TEXT), &percent);
    y += 38.0;

    let names: Vec<&str> = (side.devices.iter())
        .map(|device| device.name.as_str())
        .collect();
    let mut chosen = side.chosen;
    let area = place.row(y, 32.0);
    let icon = match which {
        Which::Speaker => "headphones",
        Which::Microphone => "microphone",
    };
    let (bottom, changed) = dropdown(ui, (which, "device"), area, icon, &names, &mut chosen);
    if changed {
        system.use_device(which, &side.devices[chosen]);
        side.chosen = chosen;
    }
    bottom + 6.0
}

/// Shows what is chosen, and all others after a click. Returns where it ends,
/// and whether something else was chosen.
fn dropdown(
    ui: &mut Ui,
    name: impl Hash + Copy,
    area: Rect,
    icon: &'static str,
    labels: &[&str],
    chosen: &mut usize,
) -> (f32, bool) {
    let open = ui.flag(name);
    let response = ui.touch(name, area);
    ui.fill(area, ui.radius(), ui.theme.control);
    ui.highlight(area, ui.radius(), response);
    let arrow = (area.right() - 16.0, area.middle().1);
    let arrow_icon = if open { "up" } else { "down" };
    ui.icon(arrow_icon, arrow, 12.0, ui.theme.text_dim);
    if response.left() {
        ui.set_flag(name, !open);
    }
    ui.icon(icon, (area.x + 18.0, area.middle().1), 16.0, ui.theme.text);
    let label = Rect::new(area.x + 34.0, area.y, area.w - 62.0, area.h);
    let current = labels.get(*chosen).copied().unwrap_or_default();
    ui.text(label, Align::Left, ui.style(TEXT), current);
    if !open {
        return (area.bottom(), false);
    }
    let old = *chosen;
    let mut y = area.bottom() + 4.0;
    let height = labels.len() as f32 * 32.0 + 6.0;
    let list = Rect::new(area.x, y, area.w, height);
    ui.fill(list, ui.radius(), ui.theme.control);
    y += 3.0;
    for (index, label) in labels.iter().enumerate() {
        let row = Rect::new(area.x + 3.0, y, area.w - 6.0, 32.0);
        if ui
            .line((name, index), row, None, label, index == old)
            .left()
        {
            *chosen = index;
            ui.set_flag(name, false);
        }
        y += 32.0;
    }
    (y + 3.0, *chosen != old)
}

/// What the user does with the list of networks.
#[derive(Default)]
pub struct NetworkState {
    /// The network that was clicked.
    open: Option<String>,
    password: String,
}

pub fn network(
    ui: &mut Ui,
    place: Place,
    mut y: f32,
    state: &mut NetworkState,
    status: &mut Status,
    system: &System,
) -> f32 {
    let network = &mut status.network;
    let middle = y + 14.0;
    ui.text(place.row(y, 28.0), Align::Left, ui.bold(TEXT), "Wi-Fi");
    if network.has_wifi {
        let right = place.x + place.width;
        if ui.switch("wifi", right, middle, &mut network.wifi_on) {
            system.set_wifi(network.wifi_on);
        }
    }
    y += 34.0;
    let message = if !network.available {
        Some(t("NetworkManager isn't running", "NetworkManager neběží"))
    } else if !network.has_wifi {
        Some(t("This computer has no Wi-Fi", "Tento počítač nemá Wi-Fi"))
    } else if !network.wifi_on {
        Some(t("Wi-Fi is off", "Wi-Fi je vypnutá"))
    } else if network.wifi.is_empty() {
        Some(t("Looking for networks…", "Hledám sítě…"))
    } else {
        None
    };
    if network.wired {
        let text = t("Connected by cable", "Připojeno kabelem");
        ui.line("wired", place.row(y, 36.0), Some("wired"), text, true);
        y += 38.0;
    }
    if let Some(message) = message {
        ui.text(place.row(y, 24.0), Align::Left, ui.dim(TEXT), message);
        return y + 30.0;
    }

    for (index, wifi) in network.wifi.iter().enumerate() {
        let row = place.row(y, 38.0);
        let open = state.open.as_ref() == Some(&wifi.name);
        if open {
            let height = if wifi.secure && !wifi.known {
                116.0
            } else {
                78.0
            };
            let radius = ui.radius();
            ui.fill(place.row(y, height), radius, ui.theme.control);
        }
        let response = ui.line(
            ("wifi", index),
            row,
            Some(wifi.icon()),
            &wifi.name,
            wifi.active,
        );
        if response.left() {
            state.open = (!open).then(|| wifi.name.clone());
            state.password.clear();
        }
        let info = match (wifi.active, wifi.secure) {
            (true, _) => t("Connected", "Připojeno"),
            (_, false) => t("Open", "Otevřená"),
            _ => "",
        };
        let part = Rect::new(row.x, row.y, row.w - 12.0, row.h);
        ui.text(part, Align::Right, ui.dim(SMALL), info);
        if info.is_empty() {
            let (x, y) = (row.right() - 18.0, row.middle().1);
            ui.icon("lock", (x, y), 12.0, ui.theme.text_dim);
        }
        y += 40.0;
        if !open {
            continue;
        }

        let inner = Rect::new(place.x + 12.0, y, place.width - 24.0, 30.0);
        let needs_password = wifi.secure && !wifi.known;
        let mut connect = false;
        let mut buttons = inner;
        if needs_password {
            let hint = t("Password", "Heslo");
            ui.field("password", inner, &mut state.password, hint, true, true);
            connect = ui.input.key == Some(crate::ui::Key::Enter);
            buttons.y += 38.0;
        }
        buttons.w = (inner.w - 8.0) / 2.0;
        if wifi.active {
            if ui.button("leave", buttons, t("Disconnect", "Odpojit"), Kind::Normal) {
                system.disconnect_wifi(&wifi.name);
                state.open = None;
            }
        } else {
            connect |= ui.button("join", buttons, t("Connect", "Připojit"), Kind::Accent);
        }
        if wifi.known {
            buttons.x += buttons.w + 8.0;
            if ui.button("forget", buttons, t("Forget", "Zapomenout"), Kind::Normal) {
                system.forget_wifi(&wifi.name);
                state.open = None;
            }
        }
        // Passwords have at least 8 characters.
        if connect && (!needs_password || state.password.chars().count() >= 8) {
            let password = needs_password.then(|| std::mem::take(&mut state.password));
            system.connect_wifi(&wifi.name, password);
            status.busy = Some(t("Connecting…", "Připojuji…").into());
            status.error = None;
            state.open = None;
        }
        y += if needs_password { 76.0 } else { 38.0 };
    }
    y
}

/// What the user does with the list of Bluetooth devices.
#[derive(Default)]
pub struct BluetoothState {
    /// The device that was clicked, by its path.
    open: Option<String>,
}

/// With `new`, there are also devices to pair.
pub fn bluetooth(
    ui: &mut Ui,
    place: Place,
    mut y: f32,
    state: &mut BluetoothState,
    status: &mut Status,
    system: &System,
    new: bool,
) -> f32 {
    let bluetooth = &mut status.bluetooth;
    ui.text(place.row(y, 28.0), Align::Left, ui.bold(TEXT), "Bluetooth");
    if bluetooth.available {
        let right = place.x + place.width;
        if ui.switch("bluetooth", right, y + 14.0, &mut bluetooth.on) {
            system.set_bluetooth(bluetooth.on, new);
        }
    }
    y += 34.0;
    let known = bluetooth
        .devices
        .iter()
        .filter(|device| device.paired)
        .count();
    let message = if !bluetooth.available {
        Some(t(
            "There is no Bluetooth adapter, or the bluetooth service isn't running.",
            "Chybí adaptér Bluetooth, nebo neběží služba bluetooth.",
        ))
    } else if !bluetooth.on {
        Some(t("Bluetooth is off", "Bluetooth je vypnuté"))
    } else if known == 0 && !new {
        Some(t("No paired devices yet", "Zatím žádná spárovaná zařízení"))
    } else {
        None
    };
    if let Some(message) = message {
        return y + ui.paragraph(place.x, y + 2.0, place.width, ui.dim(TEXT), message) + 10.0;
    }

    let mut busy = None;
    let (paired, others): (Vec<&Device>, Vec<&Device>) =
        (bluetooth.devices.iter()).partition(|device| device.paired);
    for device in paired {
        let open = state.open.as_ref() == Some(&device.path);
        if open {
            let radius = ui.radius();
            ui.fill(place.row(y, 78.0), radius, ui.theme.control);
        }
        let row = place.row(y, 38.0);
        let line = ui.line(
            &device.path,
            row,
            Some(device.icon),
            &device.name,
            device.connected,
        );
        if line.left() {
            state.open = (!open).then(|| device.path.clone());
        }
        let info = match (device.connected, device.battery) {
            (true, Some(battery)) => format!("{battery} %"),
            (true, None) => t("Connected", "Připojeno").into(),
            _ => String::new(),
        };
        let part = Rect::new(row.x, row.y, row.w - 12.0, row.h);
        ui.text(part, Align::Right, ui.dim(SMALL), &info);
        y += 40.0;
        if !open {
            continue;
        }
        let width = (place.width - 32.0) / 2.0;
        let mut button = Rect::new(place.x + 12.0, y, width, 30.0);
        let (label, kind) = match device.connected {
            true => (t("Disconnect", "Odpojit"), Kind::Normal),
            false => (t("Connect", "Připojit"), Kind::Accent),
        };
        if ui.button("bluetooth connect", button, label, kind) {
            system.connect_bluetooth(device, !device.connected);
            if !device.connected {
                busy = Some(t("Connecting…", "Připojuji…"));
            }
            state.open = None;
        }
        button.x += width + 8.0;
        if ui.button(
            "bluetooth forget",
            button,
            t("Forget", "Zapomenout"),
            Kind::Normal,
        ) {
            system.forget_bluetooth(device);
            state.open = None;
        }
        y += 38.0;
    }

    if new {
        if known > 0 {
            y += 6.0;
        }
        let title = t("New devices", "Nová zařízení");
        ui.text(place.row(y, 28.0), Align::Left, ui.bold(TEXT), title);
        let search = match bluetooth.searching {
            true => t("Searching…", "Hledám…"),
            false => t("Search", "Hledat"),
        };
        let width = ui.text_width(search, ui.style(TEXT)) + 28.0;
        let button = Rect::new(place.x + place.width - width, y, width, 28.0);
        if bluetooth.searching {
            ui.text(button, Align::Right, ui.dim(TEXT), search);
        } else if ui.button("bluetooth search", button, search, Kind::Normal) {
            system.search_bluetooth(true);
        }
        y += 36.0;
        if others.is_empty() {
            let text = t(
                "Turn on pairing on the other device, then it shows up here.",
                "Zapněte na druhém zařízení párování, pak se tu objeví.",
            );
            y += ui.paragraph(place.x, y, place.width, ui.dim(TEXT), text) + 8.0;
        }
        for device in others {
            let row = place.row(y, 38.0);
            let line = ui.line(&device.path, row, Some(device.icon), &device.name, false);
            let part = Rect::new(row.x, row.y, row.w - 12.0, row.h);
            ui.text(part, Align::Right, ui.dim(SMALL), t("Pair", "Spárovat"));
            if line.left() && status.busy.is_none() {
                system.pair_bluetooth(device);
                busy = Some(t("Pairing…", "Páruji…"));
            }
            y += 40.0;
        }
    }
    if let Some(busy) = busy {
        status.busy = Some(busy.into());
        status.error = None;
    }
    y
}

/// Shows what a Bluetooth device wants to know while pairing.
pub fn question(ui: &mut Ui, place: Place, mut y: f32, status: &mut Status) -> f32 {
    let Some(question) = status.question.clone() else {
        return y;
    };
    let text = match (question.confirm, question.code.is_empty()) {
        (true, true) => t("Pair with this device?", "Spárovat s tímto zařízením?"),
        (true, false) => t(
            "Does the other device show this number?",
            "Ukazuje druhé zařízení toto číslo?",
        ),
        (false, _) => t(
            "Type this number on the device, then press Enter there.",
            "Napište toto číslo na zařízení a stiskněte na něm Enter.",
        ),
    };
    ui.text(
        place.row(y, 24.0),
        Align::Left,
        ui.bold(TEXT),
        &question.device,
    );
    y += 24.0;
    y += ui.paragraph(place.x, y, place.width, ui.style(TEXT), text) + 4.0;
    if !question.code.is_empty() {
        ui.text(
            place.row(y, 40.0),
            Align::Left,
            ui.bold(28.0),
            &question.code,
        );
        y += 46.0;
    }
    if question.confirm {
        let mut button = Rect::new(place.x, y, 120.0, 32.0);
        let yes = ui.button(
            "question yes",
            button,
            t("Yes, pair", "Ano, spárovat"),
            Kind::Accent,
        );
        button.x += 128.0;
        let no = ui.button("question no", button, t("No", "Ne"), Kind::Normal);
        if yes || no {
            let _ = question.answer.try_send(yes);
            status.question = None;
        }
        y += 40.0;
    }
    y
}

/// A line for something that takes a while, or that went wrong.
pub fn message(ui: &mut Ui, place: Place, y: f32, status: &Status) -> f32 {
    let mut style = ui.dim(TEXT);
    let text = match (&status.busy, &status.error) {
        (Some(busy), _) => busy,
        (_, Some(error)) => {
            style.color = BAD;
            error
        }
        _ => return y,
    };
    y + ui.paragraph(place.x, y + 4.0, place.width, style, text) + 8.0
}

/// Fits into `area`, its height should be about half of its width.
pub fn battery_icon(ui: &mut Ui, (x, y): (f32, f32), battery: &Battery) {
    let body = Rect::new(x - 11.0, y - 5.5, 20.0, 11.0);
    ui.outline(body, 3.0, ui.theme.text);
    ui.fill(
        Rect::new(body.right() + 1.0, y - 2.0, 1.5, 4.0),
        0.7,
        ui.theme.text,
    );
    let color = match battery.level {
        _ if battery.charging || battery.waiting || battery.full => GOOD,
        0.0..0.15 => BAD,
        _ => ui.theme.text,
    };
    let mut level = body.inset(2.0);
    level.w = (level.w * battery.level).max(1.0);
    ui.fill(level, 1.5, color);
}

pub fn battery_text(battery: &Battery) -> String {
    if battery.full {
        return t("Fully charged", "Plně nabito").into();
    }
    if battery.waiting {
        return t("Plugged in, not charging", "V zásuvce, nenabíjí se").into();
    }
    let minutes = battery.seconds / 60;
    let time = match minutes {
        ..=0 => String::new(),
        1..60 => format!("{minutes} min"),
        _ => format!("{} h {} min", minutes / 60, minutes % 60),
    };
    match (battery.charging, time.is_empty()) {
        (true, true) => t("Charging", "Nabíjí se").into(),
        (true, false) => format!("{} {time}", t("Full in", "Nabito za")),
        (false, true) => t("On battery", "Napájení z baterie").into(),
        (false, false) => format!("{} {time}", t("Lasts", "Vydrží")),
    }
}

pub fn battery_level_color(level: f32, charging: bool) -> Color {
    match level {
        _ if charging => GOOD,
        0.0..0.15 => BAD,
        0.15..0.30 => MEDIUM,
        _ => GOOD,
    }
}

/// One battery: how full it is, and how much it has aged.
fn battery_cell(ui: &mut Ui, place: Place, mut y: f32, name: &str, cell: &Cell) -> f32 {
    ui.text(place.row(y, 20.0), Align::Left, ui.bold(TEXT), name);
    let percent = format!("{:.0} %", cell.level * 100.0);
    let state = match (cell.charging, cell.discharging) {
        (true, _) => format!("{} · {percent}", t("Charging", "Nabíjí se")),
        (_, true) => format!("{} · {percent}", t("In use", "Používá se")),
        _ if cell.at_limit => format!("{} · {percent}", t("Limit reached", "Na limitu")),
        _ => percent,
    };
    ui.text(place.row(y, 20.0), Align::Right, ui.style(TEXT), &state);
    y += 24.0;
    let color = battery_level_color(cell.level, cell.charging);
    ui.meter(place.row(y, 5.0), cell.level, color);
    y += 11.0;
    let mut details = Vec::new();
    if let Some(cycles) = cell.cycles {
        details.push(format!("{cycles} {}", t("cycles", "cyklů")));
    }
    if let Some((now, new)) = cell.capacity {
        details.push(format!("{now:.1} / {new:.1} Wh"));
    }
    let row = place.row(y, 18.0);
    ui.text(row, Align::Right, ui.dim(SMALL), &details.join(" · "));
    if let Some(health) = cell.health {
        // Most makers call a battery worn out below 80 %, and it is time for a
        // new one at about 50 %.
        let color = match health {
            0.8.. => GOOD,
            0.5..0.8 => MEDIUM,
            _ => BAD,
        };
        let label = t("Health", "Zdraví");
        ui.fill(Rect::new(row.x, row.middle().1 - 4.0, 8.0, 8.0), 4.0, color);
        let text = Rect::new(row.x + 14.0, row.y, row.w / 2.0, row.h);
        let health = format!("{label} {:.0} %", health * 100.0);
        ui.text(text, Align::Left, ui.style(SMALL), &health);
    }
    y + 28.0
}

pub fn power(ui: &mut Ui, place: Place, mut y: f32, status: &mut Status, system: &System) -> f32 {
    if let Some(battery) = &status.battery {
        let percent = format!("{} %", (battery.level * 100.0).round());
        let size = ui.text_width(&percent, ui.bold(26.0));
        ui.text(place.row(y, 36.0), Align::Left, ui.bold(26.0), &percent);
        let rest = Rect::new(place.x + size + 14.0, y, place.width - size - 14.0, 18.0);
        ui.text(rest, Align::Left, ui.style(TEXT), &battery_text(battery));
        let watts = format!("{:.1} W", battery.watts);
        let below = Rect {
            y: y + 18.0,
            ..rest
        };
        ui.text(below, Align::Left, ui.dim(SMALL), &watts);
        y += 46.0;
    }
    for (index, cell) in status.cells.iter().enumerate() {
        let name = match status.cells.len() {
            1 => t("Battery", "Baterie").to_string(),
            _ => format!("{} {}", t("Battery", "Baterie"), index + 1),
        };
        y = battery_cell(ui, place, y, &name, cell);
    }
    if let Some(limit) = &mut status.charge_limit {
        y = charge_limit(ui, place, y, limit, system);
    }
    y = profiles(ui, place, y, &mut status.profiles, system);
    if let Some(brightness) = &mut status.brightness {
        let text = t("Screen brightness", "Jas obrazovky");
        ui.text(place.row(y, 24.0), Align::Left, ui.bold(TEXT), text);
        y += 26.0;
        ui.icon("sun", (place.x + 10.0, y + 16.0), 16.0, ui.theme.text);
        let bar = Rect::new(place.x + 32.0, y, place.width - 76.0, 32.0);
        if ui.slider("brightness", bar, brightness) {
            system.set_brightness(*brightness);
        }
        let percent = format!("{}", (*brightness * 100.0).round());
        ui.text(place.row(y, 32.0), Align::Right, ui.style(TEXT), &percent);
        y += 40.0;
    }
    y
}

fn charge_limit(
    ui: &mut Ui,
    place: Place,
    y: f32,
    limit: &mut ChargeLimit,
    system: &System,
) -> f32 {
    let text = match lang::is_czech() {
        false => format!("Stop charging at {} %", limit.end),
        true => format!("Nabíjet jen do {} %", limit.end),
    };
    let row = place.row(y, 24.0);
    ui.text(row, Align::Left, ui.bold(TEXT), &text);
    if ui.switch("charge limit", row.right(), row.middle().1, &mut limit.on) {
        system.set_charge_limit(limit.on);
    }
    let help = match (limit.on, lang::is_czech()) {
        (false, false) => "A battery that is never full lasts for more years.".into(),
        (false, true) => "Baterie, která není pořád plná, vydrží víc let.".into(),
        (true, false) => format!("Charging starts again below {} %.", limit.start),
        (true, true) => format!("Nabíjení začne znovu pod {} %.", limit.start),
    };
    let width = place.width - 56.0;
    y + 24.0 + ui.paragraph(place.x, y + 24.0, width, ui.dim(SMALL), &help) + 12.0
}

fn profiles(
    ui: &mut Ui,
    place: Place,
    mut y: f32,
    profiles: &mut Profiles,
    system: &System,
) -> f32 {
    ui.text(
        place.row(y, 24.0),
        Align::Left,
        ui.bold(TEXT),
        t("Performance", "Výkon"),
    );
    y += 28.0;
    if profiles.all.is_empty() {
        let text = t(
            "Install power-profiles-daemon to change this.",
            "Pro změnu nainstalujte power-profiles-daemon.",
        );
        return y + ui.paragraph(place.x, y, place.width, ui.dim(SMALL), text) + 8.0;
    }
    let labels: Vec<&str> = profiles
        .all
        .iter()
        .map(|profile| match profile.as_str() {
            "power-saver" => t("Saver", "Úsporný"),
            "balanced" => t("Balanced", "Vyvážený"),
            "performance" => t("Performance", "Výkonný"),
            other => other,
        })
        .collect();
    let active = profiles
        .all
        .iter()
        .position(|name| *name == profiles.active);
    let mut chosen = active.unwrap_or(usize::MAX);
    if ui.choices("profile", place.row(y, 34.0), &labels, &mut chosen) {
        profiles.active = profiles.all[chosen].clone();
        system.set_profile(&profiles.active);
    }
    y + 46.0
}
