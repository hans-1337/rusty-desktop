// SPDX-License-Identifier: GPL-3.0-only

//! The pages for the hotspot, VPNs and printers.

use std::thread;

use desktop::{
    canvas::Rect,
    files::file_name,
    lang::t,
    system::{
        hotspot, packages, printers,
        vpn::{self, Vpn},
    },
    ui::{Kind, Ui},
};
use qrcode::{Color, QrCode};

use crate::{Loaded, Settings, look::full_path, pages::Page, rows::Rows};

impl Settings {
    pub fn read_connections(&self) {
        let (sender, page) = (self.sender.clone(), self.page);
        thread::spawn(move || {
            let _ = sender.send(match page {
                Page::Vpn => Loaded::Vpns(vpn::read(), vpn::downloads()),
                Page::Printers => Loaded::Printers(printers::read()),
                _ => Loaded::Hotspot(hotspot::read()),
            });
        });
    }

    /// Something that takes a while, with a text until it is done.
    pub fn change(
        &mut self,
        text: &str,
        change: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        self.status.error = None;
        self.status.busy = Some(text.into());
        self.system.task(change);
    }

    pub fn hotspot_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        if !self.status.network.has_wifi {
            let text = t(
                "This needs a Wi-Fi card and NetworkManager.",
                "Je k tomu potřeba karta Wi-Fi a NetworkManager.",
            );
            return rows.text(ui, text);
        }
        let Some(hotspot) = self.hotspot.clone() else {
            return rows.text(ui, t("One moment…", "Okamžik…"));
        };
        let free = self.status.busy.is_none();
        if !hotspot.ready {
            let text = t("One small program is missing", "Chybí jeden malý program");
            let help = t(
                "dnsmasq gives the other devices their addresses",
                "dnsmasq dává ostatním zařízením adresy",
            );
            if rows.button(ui, text, help, t("Install", "Nainstalovat")) && free {
                let text = t("Installing…", "Instaluji…");
                self.change(text, || packages::install(&packages::HOTSPOT));
            }
            return;
        }
        let help = match hotspot.on {
            true => t(
                "Other devices can use your internet",
                "Ostatní zařízení mohou používat váš internet",
            ),
            false => t(
                "Share the internet of this computer over Wi-Fi",
                "Sdílet internet tohoto počítače přes Wi-Fi",
            ),
        };
        let mut on = hotspot.on;
        let text = t("Mobile hotspot", "Mobilní hotspot");
        if rows.switch(ui, text, help, &mut on) && free {
            let (name, password) = (hotspot.name.clone(), hotspot.password.clone());
            match (on, hotspot::check(&name, &password)) {
                (true, Some(problem)) => self.status.error = Some(problem.into()),
                (true, None) => {
                    let text = t("Starting the hotspot…", "Spouštím hotspot…");
                    self.change(text, move || hotspot::start(&name, &password));
                }
                (false, _) => self.change(t("Ending…", "Ukončuji…"), hotspot::stop),
            }
            ui.memory.again = true;
        }
        if hotspot.on {
            rows.value(ui, t("Name", "Název"), &hotspot.name);
            rows.value(ui, t("Password", "Heslo"), &hotspot.password);
            rows.title(ui, t("Connect a phone", "Připojit telefon"));
            let text = t(
                "Point the camera of the phone at this picture.",
                "Namiřte na tento obrázek fotoaparát telefonu.",
            );
            rows.text(ui, text);
            return code(ui, rows, &hotspot::code(&hotspot.name, &hotspot.password));
        }
        if let Some(hotspot) = &mut self.hotspot {
            let text = t("Name", "Název");
            rows.input(ui, text, "", "", &mut hotspot.name, false);
            let text = t("Password", "Heslo");
            rows.input(ui, text, "", "", &mut hotspot.password, false);
        }
        if self.status.network.active().is_some() && !self.status.network.wired {
            let text = t(
                "Most Wi-Fi cards can only do one thing at a time: the Wi-Fi that you use now \
                 will be disconnected, so the internet has to come through a cable.",
                "Většina karet Wi-Fi umí jen jednu věc najednou: Wi-Fi, kterou teď používáte, se \
                 odpojí, takže internet musí přijít kabelem.",
            );
            rows.close(ui);
            rows.text(ui, text);
        }
    }

    pub fn vpn_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let free = self.status.busy.is_none();
        let mut wanted: Option<(Vpn, usize)> = None;
        for vpn in &self.lists.vpns {
            let label = match vpn.on {
                true => t("Disconnect", "Odpojit"),
                false => t("Connect", "Připojit"),
            };
            let kind = if vpn.on { Kind::Normal } else { Kind::Accent };
            let buttons = [(t("Remove", "Odebrat"), Kind::Flat), (label, kind)];
            let name = format!("{} ({})", vpn.name, vpn.kind);
            rows.thing.clone_from(&vpn.id);
            if let Some(button) = rows.buttons(ui, &name, &buttons) {
                wanted = Some((vpn.clone(), button));
            }
        }
        rows.thing.clear();
        if self
            .lists
            .vpns
            .iter()
            .any(|vpn| vpn.kind == "VPN" && !vpn.on)
        {
            let text = t("Password", "Heslo");
            let help = t("Only if the VPN asks for one", "Jen pokud ho VPN chce");
            rows.input(ui, text, help, "", &mut self.texts.vpn_password, true);
        }
        if let Some((vpn, button)) = wanted.filter(|_| free) {
            let password = std::mem::take(&mut self.texts.vpn_password);
            match (button, vpn.on) {
                (0, _) => self.change(t("Removing…", "Odebírám…"), move || {
                    vpn::remove(&vpn.id)
                }),
                (_, on) => {
                    let text = match on {
                        true => t("Disconnecting…", "Odpojuji…"),
                        false => t("Connecting…", "Připojuji…"),
                    };
                    self.change(text, move || vpn::switch(&vpn.id, !on, &password));
                }
            }
            ui.memory.again = true;
        }
        if self.lists.vpns.is_empty() {
            let text = t(
                "A VPN sends everything through another computer, for example the one of your \
                 company or school. They give you a file for it.",
                "VPN posílá všechno přes jiný počítač, třeba ten ve vaší firmě nebo škole. \
                 Dostanete od nich k tomu soubor.",
            );
            rows.text(ui, text);
        }
        rows.title(ui, t("Add a VPN", "Přidat VPN"));
        let mut chosen = None;
        for file in &self.lists.vpn_files {
            let help = t("From your downloads", "Ze stažených souborů");
            if rows.button(ui, &file_name(file), help, t("Add", "Přidat")) && free {
                chosen = Some(file.clone());
            }
        }
        if let Some(file) = chosen {
            self.change(t("Adding…", "Přidávám…"), move || vpn::import(&file));
            ui.memory.again = true;
        }
        let text = t("Another file", "Jiný soubor");
        let help = t(
            ".conf or .ovpn, press Enter to add it",
            ".conf nebo .ovpn, přidáte klávesou Enter",
        );
        let field = &mut self.texts.vpn_file;
        if rows.field(ui, text, help, "~/Downloads/work.conf", field) && free {
            let file = full_path(&std::mem::take(field));
            self.change(t("Adding…", "Přidávám…"), move || vpn::import(&file));
            ui.memory.again = true;
        }
    }

    pub fn printers_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let Some(printers) = self.lists.printers.clone() else {
            return rows.text(ui, t("One moment…", "Okamžik…"));
        };
        let free = self.status.busy.is_none();
        if !printers.ready {
            let text = t("Printing isn't set up yet", "Tisk ještě není nastavený");
            let help = t(
                "CUPS is the program that all Linux apps print with",
                "CUPS je program, přes který tisknou všechny aplikace v Linuxu",
            );
            if rows.button(ui, text, help, t("Install", "Nainstalovat")) && free {
                let text = t("Installing…", "Instaluji…");
                self.change(text, || packages::install(&packages::PRINTING));
                ui.memory.again = true;
            }
            return;
        }
        let mut chosen = None;
        for name in &printers.names {
            let shown = name.replace('_', " ");
            if *name == printers.default {
                rows.value(ui, &shown, t("Default", "Výchozí"));
            } else if rows.button(ui, &shown, "", t("Make default", "Nastavit jako výchozí")) {
                chosen = Some(name.clone());
            }
        }
        if let Some(name) = chosen.filter(|_| free) {
            self.change(t("Saving…", "Ukládám…"), move || {
                printers::set_default(&name)
            });
        }
        if printers.names.is_empty() {
            let text = t(
                "No printer yet. Most printers in your network show up here by themselves.",
                "Zatím žádná tiskárna. Většina tiskáren ve vaší síti se tu objeví sama.",
            );
            rows.text(ui, text);
        }
        let text = t("Add a printer", "Přidat tiskárnu");
        let help = t(
            "Opens the page of CUPS in the browser",
            "Otevře stránku CUPS v prohlížeči",
        );
        if rows.button(ui, text, help, t("Open", "Otevřít")) {
            let page = "http://localhost:631/admin";
            desktop::apps::start_command(&["xdg-open".into(), page.into()]);
        }
        if rows.button(
            ui,
            t("Look again", "Hledat znovu"),
            "",
            t("Refresh", "Obnovit"),
        ) {
            self.read_connections();
        }
        if printers.jobs.is_empty() {
            return;
        }
        rows.title(ui, t("Waiting to be printed", "Čeká na vytištění"));
        let mut cancelled = None;
        for (job, user) in &printers.jobs {
            if rows.button(ui, job, user, t("Cancel", "Zrušit")) {
                cancelled = Some(job.clone());
            }
        }
        if let Some(job) = cancelled.filter(|_| free) {
            self.change(t("Cancelling…", "Ruším…"), move || {
                printers::cancel(&job)
            });
        }
    }
}

/// A QR code, always black on white because cameras expect that.
pub fn code(ui: &mut Ui, rows: &mut Rows, text: &str) {
    let Ok(code) = QrCode::new(text) else {
        return;
    };
    let count = code.width();
    // Whole pixels, or there would be thin lines between the squares.
    let square = (200.0 / count as f32).floor().max(3.0);
    let edge = 4.0 * square;
    let side = count as f32 * square + 2.0 * edge;
    let place = rows.open(ui);
    let card = Rect::new(
        (place.x + (place.width - side) / 2.0).round(),
        rows.y + 18.0,
        side,
        side,
    );
    ui.fill(card, 10.0, [0xff; 4]);
    for (index, color) in code.to_colors().into_iter().enumerate() {
        if color == Color::Dark {
            let (column, row) = ((index % count) as f32, (index / count) as f32);
            let x = card.x + edge + column * square;
            let y = card.y + edge + row * square;
            ui.fill(Rect::new(x, y, square, square), 0.0, [0, 0, 0, 0xff]);
        }
    }
    rows.y += side + 36.0;
    rows.close(ui);
}
