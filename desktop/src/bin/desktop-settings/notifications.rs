// SPDX-License-Identifier: GPL-3.0-only

//! The page about notifications.

use desktop::{
    config::{Corner, Item, Show, Zone},
    lang::t,
    modules::Module,
    ui::Ui,
};

use crate::{Settings, rows::Rows};

impl Settings {
    pub fn notifications_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        if self.is_replaced(ui, rows, Module::Notifications) {
            return;
        }
        let config = &mut self.config.notifications;
        rows.switch(
            ui,
            t("Do not disturb", "Nerušit"),
            t(
                "Only urgent ones appear. The others wait in the list.",
                "Objeví se jen naléhavá. Ostatní počkají v seznamu.",
            ),
            &mut config.do_not_disturb,
        );
        rows.switch(
            ui,
            t("Quiet during games and videos", "Ticho při hrách a videích"),
            t(
                "While something fills the whole screen",
                "Když něco zabírá celou obrazovku",
            ),
            &mut config.quiet_in_fullscreen,
        );
        let taskbar = &mut self.config.taskbar;
        let bell = taskbar.find(Item::Notifications);
        let mut on = bell.is_some();
        let help = t(
            "Opens the list, and shows if there is something new",
            "Otevře seznam a ukáže, jestli je tam něco nového",
        );
        if rows.switch(
            ui,
            t("Bell on the taskbar", "Zvonek na panelu"),
            help,
            &mut on,
        ) {
            match bell {
                Some(spot) => {
                    taskbar.remove(spot);
                }
                None => {
                    taskbar.insert(Item::Notifications, (Zone::Right, usize::MAX));
                }
            }
        }

        let corners = [
            (Corner::BottomRight, t("Bottom right", "Vpravo dole")),
            (Corner::TopRight, t("Top right", "Vpravo nahoře")),
            (Corner::BottomLeft, t("Bottom left", "Vlevo dole")),
            (Corner::TopLeft, t("Top left", "Vlevo nahoře")),
        ];
        let labels = corners.map(|(_, label)| label.to_string());
        let current = corners
            .iter()
            .position(|(corner, _)| *corner == config.corner);
        let mut chosen = current.unwrap_or(0);
        if rows.select(ui, t("Position", "Umístění"), &labels, &mut chosen) {
            config.corner = corners[chosen].0;
        }
        let shown = format!("{:.0} s", config.seconds);
        rows.slider_with(
            ui,
            t("Time on the screen", "Doba na obrazovce"),
            (2.0, 20.0),
            1.0,
            &mut config.seconds,
            &shown,
        );
        let text = t("See how it looks", "Podívat se, jak vypadají");
        if rows.button(ui, text, "", t("Show one", "Ukázat")) {
            self.system.test_notification();
        }

        rows.title(ui, t("Apps", "Aplikace"));
        if config.apps.is_empty() {
            let text = t(
                "An app appears here after its first notification.",
                "Aplikace se tu objeví po svém prvním oznámení.",
            );
            return rows.text(ui, text);
        }
        let labels = [
            t("Show", "Zobrazit"),
            t("Only in the list", "Jen v seznamu"),
            t("Off", "Vypnout"),
        ];
        let kinds = [Show::Always, Show::List, Show::Never];
        for app in &mut config.apps {
            let current = kinds.iter().position(|show| *show == app.show);
            let mut chosen = current.unwrap_or(0);
            if rows.choices(ui, &app.name, "", &labels, &mut chosen) {
                app.show = kinds[chosen];
            }
        }
    }
}
