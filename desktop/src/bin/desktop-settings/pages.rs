// SPDX-License-Identifier: GPL-3.0-only

//! What is on each page.

use chrono::Local;
use desktop::{
    app_settings::Kind,
    canvas::Rect,
    config::{Config, Language},
    lang::t,
    panels,
    system::{audio::Which, locale, power::is_laptop},
    ui::{Align, TEXT, Ui},
};

use crate::{
    Settings,
    apps::APPS,
    rows::{Rows, plain},
    updates,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    Network,
    Bluetooth,
    #[default]
    Look,
    Animations,
    Wallpaper,
    Widgets,
    Taskbar,
    Start,
    DesktopMenu,
    Screenshot,
    Notifications,
    Displays,
    Devices,
    Sound,
    Feedback,
    Power,
    Lock,
    LockScreen,
    Keyboard,
    Time,
    Users,
    Modules,
    About,
    Hotspot,
    Vpn,
    Phone,
    Packs,
    Evening,
    Clipboard,
    Shortcuts,
    Printers,
    Disks,
    Tasks,
    Defaults,
    Startup,
    /// Of another app: which one, and which of its pages.
    App(usize, usize),
}

impl Page {
    /// By the name that the taskbar uses.
    pub fn find(name: &str) -> Page {
        // "rex", or "rex/1" for its second page.
        let (app, page) = name.split_once('/').unwrap_or((name, "0"));
        if let Some(app) = APPS.iter().position(|other| other.command == app) {
            return Page::App(app, page.parse().unwrap_or(0));
        }
        match name {
            "animations" => Page::Animations,
            "wallpaper" => Page::Wallpaper,
            "widgets" => Page::Widgets,
            "feedback" => Page::Feedback,
            "screenshot" => Page::Screenshot,
            "network" => Page::Network,
            "bluetooth" => Page::Bluetooth,
            "taskbar" => Page::Taskbar,
            "start" => Page::Start,
            "desktop-menu" => Page::DesktopMenu,
            "notifications" => Page::Notifications,
            "displays" => Page::Displays,
            "devices" => Page::Devices,
            "sound" => Page::Sound,
            "power" => Page::Power,
            "lock" | "sleep" => Page::Lock,
            "lockscreen" => Page::LockScreen,
            "keyboard" | "language" => Page::Keyboard,
            "time" => Page::Time,
            "users" => Page::Users,
            "modules" => Page::Modules,
            "about" => Page::About,
            "hotspot" => Page::Hotspot,
            "vpn" => Page::Vpn,
            "phone" => Page::Phone,
            "packs" => Page::Packs,
            "nightlight" => Page::Evening,
            "clipboard" => Page::Clipboard,
            "shortcuts" => Page::Shortcuts,
            "printers" => Page::Printers,
            "disks" => Page::Disks,
            "tasks" => Page::Tasks,
            "default-apps" => Page::Defaults,
            "startup" => Page::Startup,
            _ => Page::Look,
        }
    }

    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            Page::Network => ("wifi-2", "Wi-Fi"),
            Page::Bluetooth => ("bluetooth", "Bluetooth"),
            Page::Look => ("palette", t("Colors and style", "Barvy a styl")),
            Page::Animations => ("motion", t("Animations", "Animace")),
            Page::Wallpaper => ("picture", t("Wallpaper", "Tapeta")),
            Page::Widgets => ("widgets", t("Widgets", "Widgety")),
            Page::Taskbar => ("taskbar", t("Taskbar", "Hlavní panel")),
            Page::Start => ("start", t("Start menu", "Nabídka Start")),
            Page::DesktopMenu => ("desktop", t("Icons and menu", "Ikony a nabídka")),
            Page::Notifications => ("bell", t("Notifications", "Oznámení")),
            Page::Displays => ("display", t("Displays", "Obrazovky")),
            Page::Devices => ("mouse", t("Mouse and touchpad", "Myš a touchpad")),
            Page::Sound => ("volume", t("Sound", "Zvuk")),
            Page::Screenshot => ("camera", t("Screenshots", "Snímky obrazovky")),
            Page::Feedback => ("popup", t("Pop-ups and sounds", "Okénka a zvuky")),
            Page::Power if !is_laptop() => ("bolt", t("Performance", "Výkon")),
            Page::Power => ("battery", t("Battery and performance", "Baterie a výkon")),
            Page::LockScreen => ("lock", t("Lock screen", "Zamykací obrazovka")),
            Page::Lock => ("sleep", t("Lock and sleep", "Zámek a spánek")),
            Page::Keyboard => ("keyboard", t("Language and keyboard", "Jazyk a klávesnice")),
            Page::Time => ("clock", t("Date and time", "Datum a čas")),
            Page::Users => ("users", t("Users", "Uživatelé")),
            Page::Modules => ("modules", t("Modules", "Moduly")),
            Page::About => ("info", t("About", "O systému")),
            Page::Hotspot => ("hotspot", t("Mobile hotspot", "Mobilní hotspot")),
            Page::Vpn => ("vpn", "VPN"),
            Page::Phone => ("phone", t("Phone", "Telefon")),
            Page::Packs => (
                "packs",
                t("Icons, pointer and fonts", "Ikony, ukazatel a písma"),
            ),
            Page::Evening => ("evening", t("Night light", "Noční světlo")),
            Page::Clipboard => ("clipboard", t("Clipboard", "Schránka")),
            Page::Shortcuts => ("shortcuts", t("Keyboard shortcuts", "Klávesové zkratky")),
            Page::Printers => ("printer", t("Printers", "Tiskárny")),
            Page::Disks => ("disk", t("Disks", "Disky")),
            Page::Tasks => ("tasks", t("Running apps", "Spuštěné aplikace")),
            Page::Defaults => ("apps", t("Default apps", "Výchozí aplikace")),
            Page::Startup => ("startup", t("Startup apps", "Aplikace po spuštění")),
            Page::App(app, page) => {
                let app = &APPS[app];
                let name = app.pages.get(page).map_or("", |page| page.name.get());
                (app_icon(&app.icon), name)
            }
        }
    }

    /// What is on the page, for the search. Both languages always work.
    fn contents(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Page::Network => &[
                ("Wi-Fi networks", "Sítě Wi-Fi"),
                ("Internet", "Internet"),
                ("Password of a network", "Heslo k síti"),
            ],
            Page::Bluetooth => &[
                ("Pair headphones or a mouse", "Spárovat sluchátka nebo myš"),
                ("Bluetooth devices", "Zařízení Bluetooth"),
            ],
            Page::Look => &[
                ("Dark mode", "Tmavý režim"),
                ("Accent color", "Barva zvýraznění"),
                ("Round corners", "Zaoblené rohy"),
            ],
            Page::Animations => &[
                ("Opening and closing windows", "Otevírání a zavírání oken"),
                (
                    "Transition of the lock screen",
                    "Přechod zamykací obrazovky",
                ),
                ("Effects", "Efekty"),
            ],
            Page::Wallpaper => &[
                ("Background picture", "Obrázek na pozadí"),
                ("Moving wallpaper", "Pohyblivá tapeta"),
                ("Video as a wallpaper", "Video jako tapeta"),
            ],
            Page::Widgets => &[
                ("Clock on the wallpaper", "Hodiny na tapetě"),
                ("Calendar on the wallpaper", "Kalendář na tapetě"),
                (
                    "Processor and memory widget",
                    "Widget s procesorem a pamětí",
                ),
            ],
            Page::Feedback => &[
                ("Pop-up for the volume", "Okénko pro hlasitost"),
                ("Sound when the volume changes", "Zvuk při změně hlasitosti"),
                ("Your own sounds", "Vlastní zvuky"),
                ("Keyboard light", "Podsvícení klávesnice"),
            ],
            Page::Screenshot => &[
                ("Picture of the screen", "Fotka obrazovky"),
                ("Print key", "Klávesa Print Screen"),
            ],
            Page::App(..) => &[],
            Page::Hotspot => &[
                (
                    "Share the internet over Wi-Fi",
                    "Sdílet internet přes Wi-Fi",
                ),
                ("Password of the hotspot", "Heslo k hotspotu"),
            ],
            Page::Vpn => &[
                ("Private connection", "Soukromé připojení"),
                ("WireGuard", "WireGuard"),
                ("OpenVPN", "OpenVPN"),
            ],
            Page::Phone => &[
                ("Send files to a phone", "Poslat soubory do telefonu"),
                ("Photos from the phone", "Fotky z telefonu"),
                ("QR code", "QR kód"),
            ],
            Page::Packs => &[
                ("Icon theme", "Motiv ikon"),
                ("Mouse pointer", "Ukazatel myši"),
                ("Font", "Písmo"),
                ("Install a font", "Nainstalovat písmo"),
                ("Install icons", "Nainstalovat ikony"),
            ],
            Page::Evening => &[
                ("Warm colors in the evening", "Teplé barvy večer"),
                ("Blue light", "Modré světlo"),
                ("Dark mode in the evening", "Večer tmavý režim"),
            ],
            Page::Clipboard => &[
                ("Copied texts", "Zkopírované texty"),
                ("Clipboard history", "Historie schránky"),
            ],
            Page::Shortcuts => &[
                ("Your own shortcuts", "Vlastní zkratky"),
                ("Open an app with keys", "Otevřít aplikaci klávesami"),
            ],
            Page::Printers => &[
                ("Add a printer", "Přidat tiskárnu"),
                ("Print jobs", "Tiskové úlohy"),
            ],
            Page::Disks => &[
                ("What takes space", "Co zabírá místo"),
                ("Free disk space", "Volné místo na disku"),
                ("USB sticks", "USB disky"),
                ("Format a USB stick", "Naformátovat USB disk"),
            ],
            Page::Tasks => &[
                ("Task manager", "Správce úloh"),
                ("End an app that hangs", "Ukončit zaseknutou aplikaci"),
                ("Processor use", "Vytížení procesoru"),
            ],
            Page::Defaults => &[
                ("Web browser", "Webový prohlížeč"),
                ("Open files with", "Otevírat soubory v"),
                ("E-mail", "E-mail"),
            ],
            Page::Startup => &[
                (
                    "Start programs with the desktop",
                    "Spouštět programy s prostředím",
                ),
                ("Autostart", "Automatické spuštění"),
            ],
            Page::Taskbar => &[
                ("Move items of the taskbar", "Přesunout prvky panelu"),
                ("Taskbar position", "Umístění panelu"),
                ("Hide the taskbar", "Skrývat panel"),
                ("Floating taskbar", "Plovoucí panel"),
                ("Taskbar height", "Výška panelu"),
                ("Pinned apps on the taskbar", "Připnuté aplikace na panelu"),
                ("Battery percentage", "Procenta baterie"),
            ],
            Page::Start => &[
                ("Start menu style", "Styl nabídky Start"),
                ("Arrange the Start menu", "Uspořádat nabídku Start"),
                ("Tiles in the Start menu", "Dlaždice v nabídce Start"),
                ("Pinned apps in Start", "Připnuté aplikace ve Startu"),
                ("Logo on the Start button", "Logo na tlačítku Start"),
            ],
            Page::DesktopMenu => &[
                ("Icons on the desktop", "Ikony na ploše"),
                ("Right-click menu", "Nabídka pravého tlačítka"),
                (
                    "Add a command to the menu",
                    "Přidat příkaz do nabídky plochy",
                ),
            ],
            Page::Notifications => &[
                ("Do not disturb", "Nerušit"),
                ("Notifications of an app", "Oznámení jedné aplikace"),
                ("Position of notifications", "Umístění oznámení"),
            ],
            Page::Displays => &[
                ("Arrange monitors", "Uspořádat monitory"),
                ("Resolution", "Rozlišení"),
                ("Refresh rate", "Obnovovací frekvence"),
                ("Scale, size of text", "Měřítko, velikost textu"),
                ("Rotate the screen", "Otočit obrazovku"),
            ],
            Page::Devices => &[
                ("Mouse speed", "Rychlost myši"),
                ("Mouse acceleration", "Zrychlení myši"),
                ("Touchpad", "Touchpad"),
                ("Scrolling", "Posouvání"),
                ("Left-handed mouse", "Myš pro leváky"),
                ("Pointer size", "Velikost ukazatele"),
                ("Key repeat", "Opakování kláves"),
                ("Num Lock", "Num Lock"),
            ],
            Page::Sound => &[
                ("Volume", "Hlasitost"),
                ("Microphone", "Mikrofon"),
                ("Speakers and headphones", "Reproduktory a sluchátka"),
            ],
            Page::Power if !is_laptop() => &[("Performance", "Výkon")],
            Page::Power => &[
                ("Battery health", "Zdraví baterie"),
                ("Charge limit", "Limit nabíjení"),
                (
                    "Change over to the second battery",
                    "Přepnutí na druhou baterii",
                ),
                ("Performance", "Výkon"),
                ("Screen brightness", "Jas obrazovky"),
                ("Power saver", "Úspora energie"),
            ],
            Page::Lock => &[
                ("Lock the screen after some time", "Zamknout po nějaké době"),
                ("Sleep after some time", "Uspat po nějaké době"),
                ("Turn off the screen", "Vypnout obrazovku"),
                ("Login screen", "Přihlašovací obrazovka"),
            ],
            Page::LockScreen => &[
                ("Lock screen background", "Pozadí zamykací obrazovky"),
                ("Password field", "Pole pro heslo"),
                ("Lock screen widgets", "Widgety zamykací obrazovky"),
                ("Lock screen clock", "Hodiny zamykací obrazovky"),
            ],
            Page::Keyboard => &[
                ("Language", "Jazyk"),
                ("Keyboard layouts", "Rozložení klávesnice"),
                (
                    "Shortcut to switch layouts",
                    "Zkratka pro přepnutí rozložení",
                ),
            ],
            Page::Time => &[
                ("Time zone", "Časové pásmo"),
                ("Set the clock", "Nastavit hodiny"),
                ("Date format", "Formát data"),
            ],
            Page::Users => &[
                ("Add a user", "Přidat uživatele"),
                ("Change the password", "Změnit heslo"),
                ("Administrator", "Správce"),
            ],
            Page::Modules => &[
                ("Use another taskbar", "Použít jiný panel"),
                ("Use another notification program", "Použít jiná oznámení"),
                ("Terminal", "Terminál"),
                ("File manager", "Správce souborů"),
                ("Lock screen program", "Program na zamykání obrazovky"),
                ("Screenshot program", "Program na snímky obrazovky"),
            ],
            Page::About => &[
                ("Processor and memory", "Procesor a paměť"),
                ("Graphics card", "Grafická karta"),
                ("Kernel version", "Verze jádra"),
                ("IP address", "IP adresa"),
                ("Updates of the desktop", "Aktualizace prostředí"),
                (
                    "Look for updates at startup",
                    "Hledat aktualizace po spuštění",
                ),
            ],
        }
    }
}

/// Some pages that belong together.
pub struct Category {
    pub icon: &'static str,
    pub name: &'static str,
    pub pages: Vec<Page>,
    pub is_app: bool,
}

/// The list on the left side of the window.
pub fn categories() -> Vec<Category> {
    let own: [(&str, &str, &[Page]); 9] = [
        (
            "wifi-2",
            t("Connections", "Připojení"),
            &[
                Page::Network,
                Page::Bluetooth,
                Page::Hotspot,
                Page::Vpn,
                Page::Phone,
            ],
        ),
        (
            "palette",
            t("Appearance", "Vzhled"),
            &[
                Page::Look,
                Page::Wallpaper,
                Page::Widgets,
                Page::LockScreen,
                Page::Packs,
                Page::Animations,
            ],
        ),
        (
            "taskbar",
            t("Desktop", "Plocha"),
            &[
                Page::Taskbar,
                Page::Start,
                Page::DesktopMenu,
                Page::Shortcuts,
                Page::Clipboard,
                Page::Screenshot,
            ],
        ),
        (
            "apps",
            t("Apps", "Aplikace"),
            &[Page::Defaults, Page::Startup, Page::Tasks],
        ),
        (
            "volume",
            t("Sound and notifications", "Zvuk a oznámení"),
            &[Page::Sound, Page::Feedback, Page::Notifications],
        ),
        (
            "display",
            t("Displays and devices", "Obrazovky a zařízení"),
            &[Page::Displays, Page::Evening, Page::Devices, Page::Printers],
        ),
        (
            if is_laptop() { "battery" } else { "bolt" },
            t("Power and lock", "Napájení a zámek"),
            &[Page::Power, Page::Lock],
        ),
        (
            "clock",
            t("Language and time", "Jazyk a čas"),
            &[Page::Keyboard, Page::Time],
        ),
        (
            "info",
            t("System", "Systém"),
            &[Page::Users, Page::Disks, Page::Modules, Page::About],
        ),
    ];
    let own = own.map(|(icon, name, pages)| Category {
        icon,
        name,
        pages: pages.to_vec(),
        is_app: false,
    });
    let apps = APPS.iter().enumerate().map(|(index, app)| Category {
        icon: app_icon(&app.icon),
        name: &app.name,
        pages: (0..app.pages.len())
            .map(|page| Page::App(index, page))
            .collect(),
        is_app: true,
    });
    own.into_iter().chain(apps).collect()
}

/// Icons have to be known when the program is built, so not every name works.
fn app_icon(name: &str) -> &'static str {
    let known = [
        "terminal", "files", "folder", "code", "archive", "camera", "tray",
    ];
    let icon = known.into_iter().find(|icon| *icon == name);
    icon.unwrap_or("window")
}

/// Finds settings by a part of their name.
pub fn search(text: &str) -> Vec<(Page, &'static str)> {
    let wanted = without_accents(&plain(text));
    let fits = |name: &str| without_accents(&plain(name)).contains(&wanted);
    let mut found = Vec::new();
    for category in categories() {
        for page in category.pages {
            let (_, name) = page.label();
            // The pages of all apps are called the same, so look for the app.
            if fits(name) || category.is_app && fits(category.name) {
                found.push((page, name));
            }
            for (english, czech) in page.contents() {
                if fits(english) || fits(czech) {
                    found.push((page, t(english, czech)));
                }
            }
            let Page::App(app, index) = page else {
                continue;
            };
            let rows = APPS[app].pages[index].rows.iter();
            for row in rows.filter(|row| !matches!(row.kind, Kind::Title | Kind::Text)) {
                if row.name.all().into_iter().any(fits) {
                    found.push((page, row.name.get()));
                }
            }
        }
    }
    found
}

/// "Hlasitost" is found by "hlasit", and "myš" by "mys".
fn without_accents(text: &str) -> String {
    let plain = |char: char| match char {
        'á' => 'a',
        'č' => 'c',
        'ď' => 'd',
        'é' | 'ě' => 'e',
        'í' => 'i',
        'ň' => 'n',
        'ó' => 'o',
        'ř' => 'r',
        'š' => 's',
        'ť' => 't',
        'ú' | 'ů' => 'u',
        'ý' => 'y',
        'ž' => 'z',
        other => other,
    };
    text.chars().map(plain).collect()
}

/// Buttons to move a line of a list or to remove it.
pub fn list_buttons(
    ui: &mut Ui,
    name: &str,
    area: Rect,
    index: usize,
    count: usize,
) -> Option<Change> {
    let button = |place: f32| {
        let size = area.h;
        Rect::new(area.right() - (place + 1.0) * size, area.y, size, size)
    };
    let mut change = None;
    if index > 0 && ui.icon_button((name, "up", index), button(2.0), "up") {
        change = Some(Change::Move(index, index - 1));
    }
    if index + 1 < count && ui.icon_button((name, "down", index), button(1.0), "down") {
        change = Some(Change::Move(index, index + 1));
    }
    if ui.icon_button((name, "remove", index), button(0.0), "close") {
        change = Some(Change::Remove(index));
    }
    change
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Move(usize, usize),
    Remove(usize),
}

impl Change {
    pub fn apply<T>(self, list: &mut Vec<T>) {
        match self {
            Change::Move(from, to) => list.swap(from, to),
            Change::Remove(index) => {
                list.remove(index);
            }
        }
    }
}

impl Settings {
    /// Returns where the page ends.
    pub fn draw_page(&mut self, ui: &mut Ui, x: f32, width: f32, y: f32) -> f32 {
        let mut rows = Rows::new(self.page, x, width, y);
        match self.page {
            Page::Look => self.look_page(ui, &mut rows),
            Page::Animations => self.animations_page(ui, &mut rows),
            Page::Taskbar => self.taskbar_page(ui, &mut rows),
            Page::Start => self.start_page(ui, &mut rows),
            Page::DesktopMenu => self.desktop_menu_page(ui, &mut rows),
            Page::Wallpaper => self.wallpaper_page(ui, &mut rows),
            Page::Widgets => self.widgets_page(ui, &mut rows),
            Page::Feedback => self.feedback_page(ui, &mut rows),
            Page::Screenshot => self.screenshot_page(ui, &mut rows),
            Page::Hotspot => self.hotspot_page(ui, &mut rows),
            Page::Vpn => self.vpn_page(ui, &mut rows),
            Page::Phone => self.phone_page(ui, &mut rows),
            Page::Packs => self.packs_page(ui, &mut rows),
            Page::Evening => self.evening_page(ui, &mut rows),
            Page::Clipboard => self.clipboard_page(ui, &mut rows),
            Page::Shortcuts => self.shortcuts_page(ui, &mut rows),
            Page::Printers => self.printers_page(ui, &mut rows),
            Page::Disks => self.disks_page(ui, &mut rows),
            Page::Tasks => self.tasks_page(ui, &mut rows),
            Page::Defaults => self.defaults_page(ui, &mut rows),
            Page::Startup => self.startup_page(ui, &mut rows),
            Page::App(app, page) => self.app_page(ui, &mut rows, app, page),
            Page::Sound => {
                let (status, system) = (&mut self.status, &self.system);
                for which in [Which::Speaker, Which::Microphone] {
                    rows.panel(ui, |ui, place, y| {
                        panels::sound(ui, place, y, which, status, system)
                    });
                }
            }
            Page::Network => {
                rows.message(ui, &self.status);
                let (state, status) = (&mut self.network, &mut self.status);
                let system = &self.system;
                rows.panel(ui, |ui, place, y| {
                    panels::network(ui, place, y, state, status, system)
                });
            }
            Page::Power => {
                let (status, system) = (&mut self.status, &self.system);
                rows.panel(ui, |ui, place, y| {
                    panels::power(ui, place, y, status, system)
                });
                rows.message(ui, &self.status);
                self.two_batteries(ui, &mut rows);
            }
            Page::Lock => self.lock_page(ui, &mut rows),
            Page::LockScreen => self.lock_screen_page(ui, &mut rows),
            Page::Bluetooth => {
                rows.message(ui, &self.status);
                if self.status.question.is_some() {
                    let status = &mut self.status;
                    rows.panel(ui, |ui, place, y| panels::question(ui, place, y, status));
                }
                let (state, status) = (&mut self.bluetooth, &mut self.status);
                let system = &self.system;
                rows.panel(ui, |ui, place, y| {
                    panels::bluetooth(ui, place, y, state, status, system, true)
                });
            }
            Page::Notifications => self.notifications_page(ui, &mut rows),
            Page::Displays => self.displays_page(ui, &mut rows),
            Page::Devices => self.devices_page(ui, &mut rows),
            Page::Users => self.users_page(ui, &mut rows),
            Page::Modules => self.modules_page(ui, &mut rows),
            Page::Keyboard => self.keyboard_page(ui, &mut rows),
            Page::Time => self.time_page(ui, &mut rows),
            Page::About => self.about_page(ui, &mut rows),
        }
        rows.close(ui);
        rows.y
    }

    /// The list of pinned apps of the taskbar or of the Start menu.
    pub fn pinned_apps(
        &mut self,
        ui: &mut Ui,
        rows: &mut Rows,
        list: impl Fn(&mut Config) -> &mut Vec<String>,
    ) {
        let pinned = list(&mut self.config);
        let count = pinned.len();
        let mut change = None;
        for (index, id) in pinned.iter().enumerate() {
            let app = self.apps.iter().find(|app| app.id == *id);
            // It is loaded a moment later, or it isn't installed.
            let name = app.map_or(id.as_str(), |app| &app.name);
            let help = match app.is_none() && !self.apps.is_empty() {
                true => t("Not installed", "Není nainstalováno"),
                false => "",
            };
            let area = rows.row(ui, name, help, 100.0);
            change = change.or(list_buttons(ui, "pinned", area, index, count));
        }
        if let Some(change) = change {
            change.apply(pinned);
            ui.memory.again = true;
        }
        let more: Vec<(String, String)> = (self.apps.iter())
            .filter(|app| !pinned.contains(&app.id))
            .map(|app| (app.id.clone(), app.name.clone()))
            .collect();
        let hint = t(
            "Add an app: type its name",
            "Přidat aplikaci: napište její název",
        );
        if let Some(id) = rows.search(ui, &mut self.texts.search, hint, &more) {
            pinned.push(id);
        }
    }

    fn keyboard_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        rows.title(ui, t("Language", "Jazyk"));
        let mut language = (self.config.language == Language::Czech) as usize;
        let text = t("Taskbar and Settings", "Panel a Nastavení");
        if rows.choices(ui, text, "", &["English", "Čeština"], &mut language) {
            self.config.language = match language {
                1 => Language::Czech,
                _ => Language::English,
            };
        }
        let text = t("Other apps", "Ostatní aplikace");
        let current = self.lists.language.clone();
        let area = rows.row(
            ui,
            text,
            t("From the next login on", "Od příštího přihlášení"),
            200.0,
        );
        ui.text(area, Align::Right, ui.style(TEXT), &current);
        for language in self.lists.ready_languages.clone() {
            if same_language(&language, &current) {
                continue;
            }
            if rows.button(ui, &language, "", t("Use", "Použít")) {
                self.status.error = None;
                self.system
                    .task(move || locale::set_system_language(&language));
            }
        }
        let more: Vec<_> = (self.lists.more_languages.iter())
            .map(|name| (name.clone(), name.clone()))
            .collect();
        let hint = t(
            "Install another language, like cs_CZ or de_DE",
            "Nainstalovat další jazyk, třeba cs_CZ nebo de_DE",
        );
        if let Some(language) = rows.search(ui, &mut self.texts.search, hint, &more) {
            self.status.busy = Some(t("Installing the language…", "Instaluji jazyk…").into());
            self.status.error = None;
            self.system.task(move || locale::add_language(&language));
        }

        rows.title(ui, t("Keyboard", "Klávesnice"));
        let layouts = &mut self.config.keyboard.layouts;
        let count = layouts.len();
        let mut change = None;
        for (index, layout) in layouts.iter().enumerate() {
            let name = self.lists.layouts.iter().find(|(code, _)| code == layout);
            let name = name.map_or(layout.as_str(), |(_, name)| name);
            let area = rows.row(ui, name, layout, 100.0);
            change = change.or(list_buttons(ui, "layout", area, index, count));
        }
        // One has to stay.
        if let Some(change) = change.filter(|change| count > 1 || *change != Change::Remove(0)) {
            change.apply(layouts);
            ui.memory.again = true;
        }
        // The keyboard has room for four.
        if count < 4 {
            let more: Vec<_> = (self.lists.layouts.iter())
                .filter(|(code, _)| !layouts.contains(code))
                .cloned()
                .collect();
            let hint = t("Add a keyboard layout", "Přidat rozložení klávesnice");
            if let Some(layout) = rows.search(ui, &mut self.texts.layout, hint, &more) {
                layouts.push(layout);
            }
        }
        self.switch_keys(ui, rows);
    }

    /// The shortcut that switches between keyboard layouts.
    fn switch_keys(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let choices = [
            ("", "Win + Space"),
            ("grp:alt_shift_toggle", "Alt + Shift"),
            ("grp:shifts_toggle", "Shift + Shift"),
        ];
        let options = &mut self.config.keyboard.options;
        let active = options.split(',').find(|option| option.starts_with("grp:"));
        let mut chosen = (choices.iter())
            .position(|(option, _)| *option == active.unwrap_or_default())
            .unwrap_or(usize::MAX);
        let labels = choices.map(|(_, label)| label);
        let text = t("Switch with", "Přepínat pomocí");
        let help = t("Win + Space always works", "Win + mezerník funguje vždy");
        if rows.choices(ui, text, help, &labels, &mut chosen) {
            *options = set_switch_keys(options, choices[chosen].0);
        }
    }

    fn time_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let now = Local::now();
        let clock = &mut self.config.clock;
        let area = Rect::new(rows.x + 2.0, rows.y, rows.width, 40.0);
        let time = now.format("%H:%M").to_string();
        ui.text(area, Align::Left, ui.bold(30.0), &time);
        rows.y += 48.0;

        let mut automatic = self.lists.clock.automatic;
        let text = t("Set the time automatically", "Nastavit čas automaticky");
        let help = t("From the internet", "Z internetu");
        if rows.switch(ui, text, help, &mut automatic) {
            self.lists.clock.automatic = automatic;
            self.status.error = None;
            self.system
                .task(move || locale::set_automatic_time(automatic));
        }
        if !automatic {
            let text = t("Set it by hand", "Nastavit ručně");
            let help = t("Press Enter to use it", "Potvrďte klávesou Enter");
            let hint = now.format("%Y-%m-%d %H:%M").to_string();
            if rows.field(ui, text, help, &hint, &mut self.texts.time) {
                let time = std::mem::take(&mut self.texts.time);
                self.status.error = None;
                self.system.task(move || locale::set_time(time.trim()));
            }
        }
        rows.title(ui, t("Time zone", "Časové pásmo"));
        let area = rows.row(ui, t("Current", "Aktuální"), "", 260.0);
        let zone = self.lists.clock.zone.replace('_', " ");
        ui.text(area, Align::Right, ui.style(TEXT), &zone);
        let zones: Vec<_> = (self.lists.zones.iter())
            .map(|zone| (zone.clone(), zone.clone()))
            .collect();
        let hint = t(
            "Search for a city, like Prague",
            "Hledat město, třeba Prague",
        );
        if let Some(zone) = rows.search(ui, &mut self.texts.search, hint, &zones) {
            self.status.error = None;
            self.system.task(move || locale::set_time_zone(&zone));
        }

        rows.title(ui, t("Clock on the taskbar", "Hodiny na hlavním panelu"));
        rows.switch(ui, t("24 hours", "24 hodin"), "", &mut clock.hours_24);
        rows.switch(ui, t("Seconds", "Sekundy"), "", &mut clock.seconds);
        rows.switch(ui, t("Date", "Datum"), "", &mut clock.date);
        let formats = ["%d.%m.%Y", "%-d. %-m. %Y", "%Y-%m-%d", "%m/%d/%Y"];
        let labels = formats.map(|format| now.format(format).to_string());
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut chosen = (formats.iter())
            .position(|format| *format == clock.date_format)
            .unwrap_or(usize::MAX);
        if rows.choices(
            ui,
            t("Date format", "Formát data"),
            "",
            &labels,
            &mut chosen,
        ) {
            clock.date_format = formats[chosen].into();
        }
    }

    fn about_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let Some(about) = &self.about else {
            return rows.text(ui, t("One moment…", "Okamžik…"));
        };
        let place = rows.open(ui);
        let top = rows.y + 16.0;
        let badge = Rect::new(place.x, top, 52.0, 52.0);
        ui.fill(badge, ui.theme.corners, ui.theme.accent);
        ui.icon("display", badge.middle(), 28.0, ui.theme.on_accent);
        let line = |y: f32, h: f32| Rect::new(place.x + 68.0, top + y, place.width - 68.0, h);
        ui.text(line(2.0, 26.0), Align::Left, ui.bold(18.0), &about.computer);
        ui.text(line(28.0, 20.0), Align::Left, ui.dim(TEXT), &about.system);
        rows.y += 84.0;
        updates::rows(
            ui,
            rows,
            &mut self.config.updates,
            &mut self.update,
            &self.sender,
        );
        for group in &about.groups {
            rows.title(ui, group.title);
            for line in &group.lines {
                info_line(ui, rows, &line.name, &line.value, line.used);
            }
        }
        rows.close(ui);
        // The battery changes while the page is open, so it isn't in the list.
        if !self.status.cells.is_empty() {
            rows.title(ui, t("Battery", "Baterie"));
        }
        for (index, cell) in self.status.cells.iter().enumerate() {
            let name = format!("{} {}", t("Battery", "Baterie"), index + 1);
            let mut value = format!("{:.0} %", cell.level * 100.0);
            if let Some(health) = cell.health {
                let label = t("health", "zdraví");
                value += &format!(", {label} {:.0} %", health * 100.0);
            }
            if !cell.model.is_empty() {
                value += &format!(", {}", cell.model);
            }
            info_line(ui, rows, &name, &value, Some(cell.level));
        }
    }
}

/// Something to read, more compact than a setting.
fn info_line(ui: &mut Ui, rows: &mut Rows, name: &str, value: &str, used: Option<f32>) {
    let place = rows.open(ui);
    let row = Rect::new(place.x, rows.y + 4.0, place.width, 30.0);
    let left = Rect { w: 190.0, ..row };
    ui.text(left, Align::Left, ui.dim(TEXT), name);
    let mut right = Rect::new(row.x + 200.0, row.y, row.w - 200.0, row.h);
    if let Some(used) = used {
        let color = ui.theme.accent;
        ui.meter(
            Rect::new(right.x, row.middle().1 - 3.0, 110.0, 6.0),
            used,
            color,
        );
        right.x += 124.0;
        right.w -= 124.0;
    }
    ui.text(right, Align::Left, ui.style(TEXT), value);
    rows.y += 38.0;
}

/// "en_US.utf8" and "en_US.UTF-8" are the same.
fn same_language(a: &str, b: &str) -> bool {
    let plain = |name: &str| name.to_lowercase().replace("utf-8", "utf8");
    plain(a) == plain(b)
}

/// Replaces the keys that switch layouts, and keeps all other options.
fn set_switch_keys(options: &str, keys: &str) -> String {
    let others = options
        .split(',')
        .filter(|option| !option.is_empty() && !option.starts_with("grp:"));
    let all: Vec<&str> = others
        .chain(Some(keys).filter(|keys| !keys.is_empty()))
        .collect();
    all.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_keys_keep_other_options() {
        let old = "terminate:ctrl_alt_bksp,grp:shifts_toggle,grp_led:scroll";
        assert_eq!(
            set_switch_keys(old, ""),
            "terminate:ctrl_alt_bksp,grp_led:scroll"
        );
        assert_eq!(
            set_switch_keys("", "grp:alt_shift_toggle"),
            "grp:alt_shift_toggle"
        );
    }

    #[test]
    fn languages() {
        assert!(same_language("en_US.utf8", "en_US.UTF-8"));
        assert!(!same_language("en_US.utf8", "en_GB.UTF-8"));
    }

    #[test]
    fn every_page_is_found_by_its_name() {
        for name in [
            "taskbar",
            "start",
            "sound",
            "network",
            "power",
            "keyboard",
            "time",
            "about",
            "bluetooth",
            "displays",
            "devices",
            "users",
            "hotspot",
            "vpn",
            "phone",
            "packs",
            "nightlight",
            "clipboard",
            "shortcuts",
            "printers",
            "disks",
            "tasks",
            "default-apps",
            "startup",
        ] {
            assert_ne!(Page::find(name), Page::Look, "{name}");
        }
    }

    #[test]
    fn every_page_is_in_one_category() {
        let pages: Vec<Page> = (categories().into_iter())
            .filter(|category| !category.is_app)
            .flat_map(|category| category.pages)
            .collect();
        let different: std::collections::HashSet<_> = pages.iter().collect();
        assert_eq!(different.len(), pages.len());
        assert_eq!(pages.len(), 35);
    }

    #[test]
    fn searching() {
        let first = |text| search(text).first().map(|(page, _)| *page);
        assert_eq!(first("wallp"), Some(Page::Wallpaper));
        assert_eq!(first("Mys"), Some(Page::Bluetooth));
        assert_eq!(first("rychlost myši"), Some(Page::Devices));
        assert_eq!(first("časové"), Some(Page::Time));
        assert_eq!(first("qqq"), None);
    }
}
