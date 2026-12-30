// SPDX-License-Identifier: GPL-3.0-only

//! The page that exchanges files with a phone.

use desktop::{
    files,
    lang::t,
    system::phone::{Server, folder},
    ui::Ui,
};

use crate::{Loaded, Settings, connections::code, rows::Rows};

/// It is thrown away when another page is opened, which ends the server.
#[derive(Default)]
pub struct Phone {
    server: Option<Server>,
    /// The names of the files that came.
    pub arrived: Vec<String>,
}

impl Settings {
    pub fn phone_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let text = t(
            "Send photos and files between a phone and this computer. The phone needs no app, \
             only the same Wi-Fi.",
            "Posílejte fotky a soubory mezi telefonem a tímto počítačem. Telefon nepotřebuje \
             žádnou aplikaci, stačí stejná Wi-Fi.",
        );
        rows.text(ui, text);
        let mut on = self.phone.server.is_some();
        let text = t("Connect a phone", "Připojit telefon");
        let help = t(
            "It ends when you leave this page",
            "Skončí, když tuto stránku opustíte",
        );
        if rows.switch(ui, text, help, &mut on) {
            self.phone.server = None;
            self.status.error = None;
            if on {
                let sender = self.sender.clone();
                let arrived = move |name| {
                    let _ = sender.send(Loaded::Arrived(name));
                };
                match Server::start(Box::new(arrived)) {
                    Ok(server) => self.phone.server = Some(server),
                    Err(err) => self.status.error = Some(err),
                }
            }
            ui.memory.again = true;
        }
        let text = t("Files for the phone", "Soubory pro telefon");
        let place = folder();
        let help = t(
            "Everything in this folder shows up on the phone",
            "Vše v této složce se ukáže v telefonu",
        );
        if rows.button(ui, text, help, t("Open the folder", "Otevřít složku")) {
            match std::fs::create_dir_all(&place) {
                Ok(()) => files::open_folder(&place, &self.config.modules),
                Err(err) => self.status.error = Some(err.to_string()),
            }
        }
        let Some(server) = &self.phone.server else {
            return;
        };
        rows.title(ui, t("Scan this with the phone", "Naskenujte telefonem"));
        code(ui, rows, &server.address);
        if !self.phone.arrived.is_empty() {
            rows.title(ui, t("Just arrived", "Právě přišlo"));
            for name in self.phone.arrived.iter().rev().take(20) {
                rows.value(ui, name, "");
            }
            rows.close(ui);
        }
        let text = t(
            "The address in the picture is secret, so only show it to people you trust. In a \
             public Wi-Fi, others could read along, because the files aren't encrypted. If the \
             phone doesn't find the computer, a firewall may be in the way.",
            "Adresa v obrázku je tajná, ukazujte ji jen lidem, kterým věříte. Ve veřejné Wi-Fi by \
             mohli ostatní číst s vámi, protože soubory nejsou šifrované. Pokud telefon počítač \
             nenajde, může v tom bránit firewall.",
        );
        rows.text(ui, text);
    }
}
