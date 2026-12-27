// SPDX-License-Identifier: GPL-3.0-only

//! The page for widgets on the wallpaper.

use desktop::{
    config::{Widget, WidgetKind},
    lang::t,
    menus::{widget_icon, widget_name},
    modules::Module,
    system::power::is_laptop,
    ui::Ui,
};

use crate::{Settings, pages::list_buttons, rows::Rows};

impl Settings {
    pub fn widgets_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        if self.is_replaced(ui, rows, Module::Wallpaper) {
            return;
        }
        let widgets = &mut self.config.widgets;
        let text = t("Widgets on the wallpaper", "Widgety na tapetě");
        rows.switch(ui, text, "", &mut widgets.on);
        if !widgets.on {
            return;
        }
        let text = t("Background", "Pozadí");
        rows.slider(ui, text, (0.0, 1.0), 0.05, &mut widgets.opacity);
        let text = t("Hold them in place", "Držet na místě");
        let help = t(
            "Otherwise, you can move them with the mouse",
            "Jinak je můžete přesouvat myší",
        );
        rows.switch(ui, text, help, &mut widgets.locked);

        rows.title(ui, t("On the wallpaper", "Na tapetě"));
        if widgets.items.is_empty() {
            rows.text(ui, t("Nothing yet.", "Zatím nic."));
        }
        let count = widgets.items.len();
        let mut change = None;
        for (index, widget) in widgets.items.iter_mut().enumerate() {
            let name = widget_name(widget.kind);
            // The same kind can be there twice.
            rows.group_number = index;
            let area = rows.row(ui, name, "", 330.0);
            let slider = desktop::canvas::Rect::new(area.x, area.y, 170.0, area.h);
            let mut size = (widget.size - 0.5) / 2.5;
            if ui.slider(("widget size", index), slider, &mut size) {
                widget.size = ((0.5 + size * 2.5) * 20.0).round() / 20.0;
            }
            let shown = format!("{:.0} %", widget.size * 100.0);
            let text = desktop::canvas::Rect::new(slider.right() + 6.0, area.y, 50.0, area.h);
            ui.text(
                text,
                desktop::ui::Align::Left,
                ui.dim(desktop::ui::SMALL),
                &shown,
            );
            change = change.or(list_buttons(ui, "widget", area, index, count));
        }
        rows.group_number = 0;
        if let Some(change) = change {
            change.apply(&mut widgets.items);
            ui.memory.again = true;
        }

        rows.title(ui, t("Add", "Přidat"));
        for kind in WidgetKind::ALL {
            // Nothing to show on a desktop computer.
            if kind == WidgetKind::Battery && !is_laptop() {
                continue;
            }
            let icon = widget_icon(kind);
            if (rows.line(ui, widget_name(kind), icon, t("Add", "Přidat"))).left() {
                // Below each other, so that none hides another one.
                let place = widgets.items.len() as i32;
                widgets.items.push(Widget {
                    kind,
                    x: 1480 - place / 3 * 320,
                    y: 40 + place % 3 * 300,
                    size: 1.0,
                });
                ui.memory.again = true;
            }
        }
        let text = t(
            "A right click on a widget changes its size or removes it.",
            "Pravým tlačítkem na widgetu změníte jeho velikost nebo ho odeberete.",
        );
        rows.text(ui, text);
    }
}
