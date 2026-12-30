// SPDX-License-Identifier: GPL-3.0-only

//! The page with everything that runs.

use std::time::Duration;

use desktop::{
    apps::App,
    canvas::Rect,
    lang::t,
    system::{
        hardware::{Meter, size},
        tasks::{self, Task, Tasks, app_of, is_desktop},
    },
    ui::{Align, Kind, TEXT, Ui},
};
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::{
    Settings,
    pages::Page,
    rows::{Rows, plain},
};

const EVERY: Duration = Duration::from_secs(2);
const MOST: usize = 60;

#[derive(Default)]
pub struct TaskList {
    list: Vec<Task>,
    reader: Tasks,
    meter: Meter,
    /// A timer is running already.
    watching: bool,
    by_memory: bool,
    /// Also programs of the system.
    all: bool,
    /// The one that was clicked.
    open: Option<(String, bool)>,
}

impl TaskList {
    fn read(&mut self) {
        self.meter.read();
        self.list = self.reader.read();
        // The most demanding ones first.
        let by_memory = self.by_memory;
        self.list.sort_by(|a, b| match by_memory {
            true => b.memory.cmp(&a.memory),
            false => (b.processor.total_cmp(&a.processor)).then(b.memory.cmp(&a.memory)),
        });
    }
}

impl Settings {
    pub fn start_tasks(&mut self) {
        self.tasks.open = None;
        self.tasks.read();
        if self.tasks.watching {
            return;
        }
        // The first time only shows the memory, so look again soon.
        let timer = Timer::from_duration(Duration::from_millis(400));
        let started = self.events.insert_source(timer, |_, _, settings| {
            if settings.page != Page::Tasks {
                settings.tasks.watching = false;
                return TimeoutAction::Drop;
            }
            settings.tasks.read();
            settings.needs_draw = true;
            TimeoutAction::ToDuration(EVERY)
        });
        self.tasks.watching = started.is_ok();
    }

    pub fn tasks_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let load = &self.tasks.meter.load;
        let percent = |part: f32| format!("{:.0} %", part * 100.0);
        let text = t("Processor", "Procesor");
        rows.used(
            ui,
            "speed",
            (text, ""),
            load.processor,
            &percent(load.processor),
        );
        let (used, all) = load.memory_bytes;
        let memory = format!("{} / {}", size(used as f32), size(all as f32));
        rows.used(
            ui,
            "modules",
            (t("Memory", "Paměť"), ""),
            load.memory,
            &memory,
        );
        rows.close(ui);

        let mut order = self.tasks.by_memory as usize;
        let labels = [t("Processor", "Procesor"), t("Memory", "Paměť")];
        if rows.choices(ui, t("Sort by", "Řadit podle"), "", &labels, &mut order) {
            self.tasks.by_memory = order == 1;
            self.tasks.read();
        }
        let text = t("Show programs of the system", "Ukázat i programy systému");
        rows.switch(ui, text, "", &mut self.tasks.all);
        rows.close(ui);

        let hint = t("Find a program", "Najít program");
        rows.filter(ui, &mut self.texts.search, hint);
        let wanted = plain(&self.texts.search);
        let mut count = 0;
        let mut ended = None;
        for task in &self.tasks.list {
            let app = app_of(&task.name, &self.apps);
            let part = !task.own || is_desktop(&task.name);
            if count >= MOST || part && !self.tasks.all {
                continue;
            }
            let mut shown = App::unknown(&task.name);
            if let Some(app) = app {
                shown = app.clone();
            }
            let fits = |name: &str| plain(name).contains(&wanted);
            if !fits(&shown.name) && !fits(&task.name) {
                continue;
            }
            count += 1;
            let key = (task.name.clone(), task.own);
            let open = self.tasks.open.as_ref() == Some(&key);
            if one_task(ui, rows, task, &shown) {
                self.tasks.open = (!open).then_some(key);
                ui.memory.again = true;
            }
            if open && !part {
                let buttons = [
                    (t("Force it to end", "Vynutit ukončení"), Kind::Normal),
                    (t("End", "Ukončit"), Kind::Accent),
                ];
                let text = t(
                    "Unsaved work may be lost",
                    "Neuložená práce se může ztratit",
                );
                if let Some(button) = rows.buttons(ui, text, &buttons) {
                    ended = Some((task.clone(), button == 0));
                }
            } else if open {
                let text = t(
                    "The system or the desktop needs it",
                    "Potřebuje ho systém nebo prostředí",
                );
                rows.value(ui, text, "");
            }
        }
        if count == 0 {
            rows.text(ui, t("Nothing found", "Nic nenalezeno"));
        }
        if let Some((task, force)) = ended {
            self.status.error = tasks::end(&task, force).err();
            self.tasks.open = None;
            ui.memory.again = true;
        }
    }
}

/// Returns true if it was clicked.
fn one_task(ui: &mut Ui, rows: &mut Rows, task: &Task, app: &App) -> bool {
    let count = task.processes.len();
    let help = match (count, app.name == task.name) {
        (1, true) => String::new(),
        (1, false) => task.name.clone(),
        _ => format!("{}, {count}×", task.name),
    };
    let whole = Rect::new(rows.x, rows.y, rows.width, crate::rows::ROW);
    let response = ui.touch(("task", &task.name, task.own), whole);
    let area = rows.app_row(ui, app, &help, 180.0);
    ui.highlight(whole.inset(5.0), ui.radius(), response);
    let left = Rect { w: 80.0, ..area };
    let busy = task.processor > 0.25;
    let mut style = if busy { ui.bold(TEXT) } else { ui.dim(TEXT) };
    if busy {
        style.color = ui.theme.text;
    }
    let processor = format!("{:.0} %", task.processor * 100.0);
    ui.text(left, Align::Right, style, &processor);
    ui.text(area, Align::Right, ui.dim(TEXT), &size(task.memory as f32));
    response.left()
}
