// SPDX-License-Identifier: GPL-3.0-only

//! Notifications: the cards in the corner of the screen, and the list that
//! opens from the bell.
//!
//! A new one is on the screen for some seconds. Then it stays in the list until
//! the user closes it, or the app takes it back.

use std::{
    thread,
    time::{Duration, Instant},
};

use chrono::{DateTime, Local};
use cosmic_client_toolkit::cosmic_protocols::toplevel_info::v1::client::zcosmic_toplevel_handle_v1::State as WindowState;
use desktop::{
    canvas::Rect,
    config::{Config, Corner, Edge, NotifyingApp, Show, Visibility},
    files,
    lang::{self, t},
    modules::Module,
    panels::BAD,
    system::{
        notifications::{self, Message, Notice, Reason, Stays},
        power::Cell,
    },
    ui::{Align, Kind, SMALL, TEXT, Ui},
};
use smithay_client_toolkit::{
    activation::{ActivationHandler, RequestDataExt},
    delegate_activation,
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        client::protocol::{wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};

use crate::{Taskbar, View, buttons::Click, popups::Popup};

/// The width of a card on the screen.
const WIDTH: f32 = 360.0;
/// Around the cards.
const GAP: f32 = 10.0;
const PAD: f32 = 14.0;
/// More than this are only in the list.
const MOST_ON_SCREEN: usize = 5;
const MOST_IN_LIST: usize = 60;
/// Nobody needs settings for more apps than this.
const MOST_APPS: usize = 80;

#[derive(Default)]
pub struct Notices {
    /// The newest one comes first.
    all: Vec<Entry>,
    /// Another desktop shows them.
    pub taken: bool,
    /// The mouse is on the cards, so they wait.
    held: bool,
    /// Wakes us up when the next card has to go.
    timer: Option<RegistrationToken>,
}

struct Entry {
    notice: Notice,
    /// Until when it is on the screen. `None` if it is only in the list.
    on_screen: Option<Until>,
    seen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Until {
    Closed,
    Time(Instant),
}

/// The surface with the cards. As high as the screen, but clicks next to the
/// cards go to the windows below.
pub struct NoticeWindow {
    pub output: WlOutput,
    pub layer: LayerSurface,
    pub view: View,
    pub panel: Rect,
}

/// What the user wants with a card.
enum Act {
    Open(u32),
    Button(u32, String),
    Close(u32),
}

impl Notices {
    /// Returns the ones that have to go for it.
    fn add(&mut self, notice: Notice, on_screen: bool, seconds: f32, now: Instant) -> Vec<Notice> {
        let until = match notice.stays {
            _ if notice.urgent => Until::Closed,
            Stays::Forever => Until::Closed,
            Stays::Usual => Until::Time(now + Duration::from_secs_f32(seconds.clamp(1.0, 60.0))),
            Stays::For(time) => Until::Time(now + time.min(Duration::from_secs(3600))),
        };
        let entry = Entry {
            on_screen: on_screen.then_some(until),
            seen: false,
            notice,
        };
        // A newer version of an old one takes its place, so the cards don't
        // jump while a download reports its progress.
        let old = self.position(entry.notice.id);
        match old.filter(|index| self.all[*index].on_screen.is_some() == on_screen) {
            Some(index) => self.all[index] = entry,
            None => {
                if let Some(index) = old {
                    self.all.remove(index);
                }
                self.all.insert(0, entry);
            }
        }
        // Urgent ones stay on the screen, even if there are many.
        let cards = self
            .all
            .iter_mut()
            .filter(|entry| entry.on_screen.is_some());
        for entry in cards.skip(MOST_ON_SCREEN) {
            if !entry.notice.urgent {
                entry.on_screen = None;
            }
        }
        let mut gone = self.drop_passing();
        while self.all.len() > MOST_IN_LIST {
            gone.extend(self.all.pop().map(|entry| entry.notice));
        }
        gone
    }

    fn position(&self, id: u32) -> Option<usize> {
        self.all.iter().position(|entry| entry.notice.id == id)
    }

    fn remove(&mut self, id: u32) -> Option<Notice> {
        let index = self.position(id)?;
        Some(self.all.remove(index).notice)
    }

    /// Those that don't go to the list.
    fn drop_passing(&mut self) -> Vec<Notice> {
        let passing = |entry: &mut Entry| entry.notice.passing && entry.on_screen.is_none();
        self.all
            .extract_if(.., passing)
            .map(|entry| entry.notice)
            .collect()
    }

    /// Takes cards from the screen whose time is over. Returns those that are
    /// gone completely.
    fn expire(&mut self, now: Instant) -> Vec<Notice> {
        if self.held {
            return Vec::new();
        }
        for entry in &mut self.all {
            if let Some(Until::Time(time)) = entry.on_screen
                && time <= now
            {
                entry.on_screen = None;
            }
        }
        self.drop_passing()
    }

    /// When the next card has to go.
    fn next(&self) -> Option<Instant> {
        let times = self.all.iter().filter_map(|entry| match entry.on_screen {
            Some(Until::Time(time)) if !self.held => Some(time),
            _ => None,
        });
        times.min()
    }

    /// The cards wait while the mouse is on them, and a moment longer.
    fn hold(&mut self, held: bool, now: Instant) {
        if !held && self.held {
            for entry in &mut self.all {
                if let Some(Until::Time(time)) = &mut entry.on_screen {
                    *time = (*time).max(now + Duration::from_secs(2));
                }
            }
        }
        self.held = held;
    }

    /// The app has quit, so nobody listens to the buttons anymore.
    fn app_quit(&mut self, sender: &str) {
        for entry in &mut self.all {
            if entry.notice.sender == sender {
                entry.notice.buttons.clear();
                entry.notice.opens = false;
            }
        }
    }

    fn see_all(&mut self) -> Vec<Notice> {
        for entry in &mut self.all {
            entry.seen = true;
            entry.on_screen = None;
        }
        self.drop_passing()
    }

    fn any_on_screen(&self) -> bool {
        self.all.iter().any(|entry| entry.on_screen.is_some())
    }

    pub fn any_new(&self) -> bool {
        (self.all.iter()).any(|entry| !entry.seen && !entry.notice.passing)
    }
}

/// Batteries that are used until they are almost empty, although there is a
/// fuller one.
fn low_batteries(cells: &[Cell]) -> Vec<usize> {
    let low = |cell: &Cell| cell.discharging && cell.level < 0.09;
    let better = |cell: &Cell| cells.iter().any(|other| other.level > cell.level + 0.05);
    let cells = cells.iter().enumerate();
    cells
        .filter(|(_, cell)| low(cell) && better(cell))
        .map(|(index, _)| index)
        .collect()
}

impl Taskbar {
    pub fn notice_message(&mut self, message: Message) {
        match message {
            Message::New(notice) => self.new_notice(*notice),
            Message::Close(id) => {
                if let Some(notice) = self.notices.remove(id) {
                    notifications::closed(&notice, Reason::ByApp);
                }
            }
            Message::Gone(sender) => self.notices.app_quit(&sender),
            Message::Taken => self.notices.taken = true,
            Message::Ours => self.notices.taken = false,
        }
        self.notices_changed();
    }

    /// With two batteries, one can be empty while both together look fine. Some
    /// computers turn off then.
    pub fn watch_batteries(&mut self) {
        let cells = &self.status.cells;
        let low = low_batteries(cells);
        let new = low.iter().find(|index| !self.low_batteries.contains(index));
        if let Some(index) = new {
            let title = t("Please plug in the computer", "Zapojte prosím počítač");
            let level = (cells[*index].level * 100.0).round();
            let text = match lang::is_czech() {
                true => format!(
                    "Baterie {} má jen {level} % a počítač nepřepnul na druhou.",
                    index + 1
                ),
                false => format!(
                    "Battery {} is at {level} %, and the computer didn't change to the other one.",
                    index + 1
                ),
            };
            // It arrives like that of any other program.
            thread::spawn(move || notifications::send_urgent(title, &text));
        }
        self.low_batteries = low;
    }

    fn new_notice(&mut self, notice: Notice) {
        self.remember_app(&notice);
        let config = &self.config.notifications;
        let show = config.show(&notice.app.id);
        if show == Show::Never {
            return notifications::closed(&notice, Reason::Expired);
        }
        let quiet = config.do_not_disturb || config.quiet_in_fullscreen && self.is_fullscreen();
        // With the list open, it appears there.
        let list_open = self.is_open(&Popup::Notifications);
        let on_screen = show == Show::Always && (!quiet || notice.urgent) && !list_open;
        let gone = (self.notices).add(notice, on_screen, config.seconds, Instant::now());
        expired(gone);
        if list_open {
            expired(self.notices.see_all());
        }
    }

    /// The Settings app has a list of all apps that send notifications.
    fn remember_app(&mut self, notice: &Notice) {
        let known = &self.config.notifications.apps;
        let app = &notice.app;
        if known.iter().any(|known| known.id == app.id) || known.len() >= MOST_APPS {
            return;
        }
        let new = NotifyingApp {
            id: app.id.clone(),
            name: app.name.clone(),
            show: Show::Always,
        };
        // Someone may be editing the file by hand right now. If it has a
        // mistake, saving would undo their work.
        match Config::read() {
            Ok(_) => self.change_config(|config| config.notifications.apps.push(new)),
            Err(_) => self.config.notifications.apps.push(new),
        }
    }

    /// A game or a video fills the screen.
    pub fn is_fullscreen(&self) -> bool {
        self.windows.toplevels().any(|window| {
            window.state.contains(&WindowState::Fullscreen)
                && window.state.contains(&WindowState::Activated)
        })
    }

    pub fn notice_command(&mut self, id: u32, click: Option<&str>) {
        let Some(index) = self.notices.position(id) else {
            return;
        };
        let notice = self.notices.all[index].notice.clone();
        match click {
            None => {
                self.notices.remove(id);
                notifications::closed(&notice, Reason::ByUser);
            }
            // The app doesn't do anything itself, so show its window.
            Some("default") if !notice.opens => {
                self.show_app(&notice);
                self.notice_command(id, None);
            }
            Some(key) if notice.sender.is_empty() => {
                self.use_own_notice(&notice, key);
                self.notices.remove(id);
            }
            Some(key) => self.ask_token(id, key),
        }
        self.notices_changed();
    }

    /// One of a screenshot, or about an update.
    fn use_own_notice(&mut self, notice: &Notice, key: &str) {
        if self.use_update_notice(notice, key) {
            return;
        }
        let Some(file) = &notice.file else {
            return;
        };
        match (key, file.parent()) {
            ("folder", Some(folder)) => files::open_folder(folder, &self.config.modules),
            ("trash", _) => {
                if let Err(err) = files::move_to_trash(file) {
                    eprintln!("Couldn't move {} to the trash: {err}", file.display());
                }
            }
            _ => files::open_file(file.clone()),
        }
    }

    fn show_app(&self, notice: &Notice) {
        let app = &notice.app;
        let button = self.buttons.iter().find(|button| button.app == app.id);
        let window = button.and_then(|button| {
            let latest = button
                .windows
                .iter()
                .max_by_key(|window| window.last_used)?;
            Some(latest.id.clone())
        });
        match window {
            Some(window) => self.click(Click::Show(window), &app.id),
            None if !app.command.is_empty() => app.start(),
            None => {}
        }
    }

    /// An app may only bring its window to the front with a token from the
    /// window manager. It proves that the user has clicked on something.
    fn ask_token(&self, id: u32, key: &str) {
        let request = Request {
            notice: id,
            key: key.into(),
            click: self.seat.clone().map(|seat| (seat, self.serial)),
        };
        match &self.activation {
            Some(activation) => activation.request_token_with_data(&self.qh, request),
            None => eprintln!("This desktop doesn't let apps show their window"),
        }
    }

    fn use_notice(&mut self, id: u32, key: &str, token: &str) {
        let Some(index) = self.notices.position(id) else {
            return;
        };
        let notice = self.notices.all[index].notice.clone();
        notifications::used(&notice, key, Some(token).filter(|token| !token.is_empty()));
        if !notice.resident {
            self.notices.remove(id);
            notifications::closed(&notice, Reason::ByUser);
        }
        self.notices_changed();
    }

    /// The list was opened.
    pub fn see_notices(&mut self) {
        expired(self.notices.see_all());
        self.notices_changed();
    }

    pub fn change_do_not_disturb(&mut self) {
        self.change_config(|config| {
            let on = &mut config.notifications.do_not_disturb;
            *on = !*on;
        });
    }

    /// The mouse came to the cards or left them.
    pub fn hold_notices(&mut self, held: bool) {
        if held == self.notices.held {
            return;
        }
        self.notices.hold(held, Instant::now());
        self.set_notice_timer();
    }

    /// Opens or closes the window with the cards, and draws everything again.
    pub fn notices_changed(&mut self) {
        if !self.notices.any_on_screen() {
            self.notice_window = None;
            // Nobody tells us that the mouse left a closed window.
            self.notices.hold(false, Instant::now());
        } else if self.notice_window.is_none() {
            self.open_notice_window();
        }
        self.set_notice_timer();
        self.redraw_all();
    }

    fn set_notice_timer(&mut self) {
        if let Some(timer) = self.notices.timer.take() {
            self.events.remove(timer);
        }
        let Some(next) = self.notices.next() else {
            return;
        };
        let timer = Timer::from_deadline(next);
        let added = self.events.insert_source(timer, |_, _, taskbar| {
            taskbar.notices.timer = None;
            expired(taskbar.notices.expire(Instant::now()));
            taskbar.notices_changed();
            TimeoutAction::Drop
        });
        match added {
            Ok(timer) => self.notices.timer = Some(timer),
            Err(err) => eprintln!("Notifications won't disappear: {err}"),
        }
    }

    /// The window manager keeps the place of the bar free, except if windows may
    /// go below it.
    pub fn keep_off_bar(&self, layer: &LayerSurface) {
        let taskbar = &self.config.taskbar;
        if taskbar.visibility == Visibility::Above && self.is_built_in(Module::Taskbar) {
            let bar = (taskbar.thickness() + taskbar.gap()) as i32;
            match taskbar.position {
                Edge::Bottom => layer.set_margin(0, 0, bar, 0),
                Edge::Top => layer.set_margin(bar, 0, 0, 0),
                Edge::Left => layer.set_margin(0, 0, 0, bar),
                Edge::Right => layer.set_margin(0, bar, 0, 0),
            }
        }
    }

    fn open_notice_window(&mut self) {
        let Some(bar) = self.bars.get(self.bar_in_use()) else {
            return;
        };
        let (output, scale) = (bar.output.clone(), bar.view.scale);
        let surface = self.compositor.create_surface(&self.qh);
        let name = Some("notifications");
        let shell = &self.layer_shell;
        let layer =
            shell.create_layer_surface(&self.qh, surface, Layer::Overlay, name, Some(&output));
        let side = match self.config.notifications.corner {
            Corner::BottomRight | Corner::TopRight => Anchor::RIGHT,
            Corner::BottomLeft | Corner::TopLeft => Anchor::LEFT,
        };
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | side);
        layer.set_size((WIDTH + 2.0 * GAP) as u32, 0);
        self.keep_off_bar(&layer);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        self.notice_window = Some(NoticeWindow {
            output,
            layer,
            // The size stays zero until the window manager is ready for it.
            view: View::new((0.0, 0.0), scale),
            panel: Rect::default(),
        });
    }

    /// The cards on the screen. Returns the part that reacts to the mouse.
    pub fn draw_notices(&mut self, ui: &mut Ui) -> Rect {
        let (width, height) = ui.size();
        let corner = self.config.notifications.corner;
        let down = matches!(corner, Corner::TopRight | Corner::TopLeft);
        let mut act = None;
        // The newest one is next to the corner.
        let mut y = if down { GAP } else { height - GAP };
        let cards = self.notices.all.iter();
        for entry in cards.filter(|entry| entry.on_screen.is_some()) {
            let card = Card::new(ui, &entry.notice, WIDTH, 4);
            let full = match down {
                true => y + card.height > height,
                false => y - card.height < 0.0,
            };
            if full {
                break;
            }
            let top = if down { y } else { y - card.height };
            let area = Rect::new(GAP, top, WIDTH, card.height);
            ui.fill(area, ui.theme.corners, ui.theme.background);
            act = act.or(card.draw(ui, &entry.notice, area));
            y = if down {
                area.bottom() + GAP
            } else {
                area.y - GAP
            };
        }
        self.do_act(act);
        match down {
            true => Rect::new(0.0, 0.0, width, y),
            false => Rect::new(0.0, y, width, height - y),
        }
    }

    fn do_act(&mut self, act: Option<Act>) {
        match act {
            Some(Act::Open(id)) => {
                self.notice_command(id, Some("default"));
                self.close_popup();
            }
            Some(Act::Button(id, key)) => self.notice_command(id, Some(&key)),
            Some(Act::Close(id)) => self.notice_command(id, None),
            None => {}
        }
    }

    /// The list that opens from the bell.
    pub fn draw_notice_list(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let inner = Rect::new(panel.x + PAD, panel.y + 10.0, panel.w - 2.0 * PAD, 32.0);
        ui.text(
            inner,
            Align::Left,
            ui.bold(15.0),
            t("Notifications", "Oznámení"),
        );
        let empty = self.notices.all.is_empty();
        if !empty {
            let label = t("Clear all", "Smazat vše");
            let width = ui.text_width(label, ui.style(TEXT)) + 24.0;
            let button = Rect::new(inner.right() - width, inner.y, width, inner.h);
            if ui.button("clear", button, label, Kind::Flat) {
                for entry in std::mem::take(&mut self.notices.all) {
                    notifications::closed(&entry.notice, Reason::ByUser);
                }
                ui.memory.again = true;
            }
        }
        let mut y = inner.bottom() + 4.0;

        let row = Rect::new(inner.x, y, inner.w, 32.0);
        let (icon, color) = match self.config.notifications.do_not_disturb {
            true => ("bell-off", ui.accent_text()),
            false => ("bell", ui.theme.text),
        };
        ui.icon(icon, (row.x + 8.0, row.middle().1), 16.0, color);
        let label = Rect::new(row.x + 28.0, row.y, row.w - 80.0, row.h);
        let text = t("Do not disturb", "Nerušit");
        ui.text(label, Align::Left, ui.style(TEXT), text);
        let mut quiet = self.config.notifications.do_not_disturb;
        if ui.switch("quiet", row.right(), row.middle().1, &mut quiet) {
            self.change_do_not_disturb();
        }
        y = row.bottom() + 8.0;

        if self.notices.taken || empty {
            let text = match self.notices.taken {
                true => t(
                    "Another desktop is running and shows the notifications.",
                    "Běží jiné prostředí, které oznámení zobrazuje.",
                ),
                false => t("Nothing new", "Nic nového"),
            };
            y += ui.paragraph(inner.x, y + 12.0, inner.w, ui.dim(TEXT), text) + 28.0;
        } else {
            // Many of them scroll. The line for the settings stays in place.
            let most = (ui.size().1 - (y - panel.y) - 60.0).clamp(80.0, 520.0);
            let known = ui.memory_number("cards").clamp(40.0, most);
            let area = Rect::new(panel.x, y, panel.w, known);
            let mut end = ui.begin_scroll("cards", area);
            let start = end;
            let mut act = None;
            for entry in &self.notices.all {
                let card = Card::new(ui, &entry.notice, inner.w, 12);
                let place = Rect::new(inner.x, end, inner.w, card.height);
                ui.fill(place, ui.theme.corners, ui.theme.card);
                act = act.or(card.draw(ui, &entry.notice, place));
                end = place.bottom() + 8.0;
            }
            ui.end_scroll(end);
            ui.remember_number("cards", end - start);
            if act.is_some() {
                ui.memory.again = true;
            }
            self.do_act(act);
            y = area.bottom();
        }
        self.settings_line(
            ui,
            panel,
            y,
            t("More settings", "Další nastavení"),
            "notifications",
        )
    }
}

/// Tells the apps about those whose time is over.
fn expired(gone: Vec<Notice>) {
    for notice in gone {
        notifications::closed(&notice, Reason::Expired);
    }
}

/// How a notification is laid out: what is where depends on how long the text is.
struct Card {
    height: f32,
    /// How high the picture is, if that is above the text.
    large: f32,
    title: Vec<String>,
    text: Vec<String>,
    /// Where the texts start and how wide they are, from the edge of the card.
    left: f32,
    width: f32,
    /// Where the buttons start, and how many are next to each other.
    buttons: f32,
    columns: usize,
}

const TOP: f32 = 34.0;
const PICTURE: f32 = 44.0;
const TITLE_LINE: f32 = 20.0;
const TEXT_LINE: f32 = 19.0;
const BUTTON: f32 = 30.0;

impl Card {
    /// `lines` is how much of a long text can be read.
    fn new(ui: &mut Ui, notice: &Notice, width: f32, lines: usize) -> Self {
        let above = notice.picture.as_ref().filter(|_| notice.large);
        let picture = notice.picture.is_some() && !notice.large;
        let large = above.map_or(0.0, |picture| {
            // It is twice as large as on the screen, see `PREVIEW`.
            let zoom = ((width - 2.0 * PAD) / picture.width() as f32).min(0.5);
            (picture.height() as f32 * zoom).round() + 10.0
        });
        let left = PAD + if picture { PICTURE + 12.0 } else { 0.0 };
        let width = width - left - PAD;
        let title = ui.lines(&notice.title, ui.bold(TEXT + 0.5), width, 2);
        let text = ui.lines(&notice.text, ui.style(TEXT), width, lines);
        let mut height = title.len() as f32 * TITLE_LINE + text.len() as f32 * TEXT_LINE;
        if picture {
            height = height.max(PICTURE);
        }
        let mut height = TOP + large + height + 12.0;
        let buttons = height;
        // Long labels need the whole width.
        let count = notice.buttons.len();
        let whole = left + width - PAD;
        let columns = (1..=count.min(3)).rev().find(|columns| {
            let space = (whole - (*columns as f32 - 1.0) * 6.0) / *columns as f32 - 14.0;
            let mut labels = notice.buttons.iter();
            labels.all(|button| ui.text_width(&button.label, ui.style(TEXT)) <= space)
        });
        let columns = columns.unwrap_or(1);
        height += count.div_ceil(columns) as f32 * (BUTTON + 6.0);
        if count > 0 {
            height += 6.0;
        }
        Card {
            height: height.round(),
            large,
            title,
            text,
            left,
            width,
            buttons,
            columns,
        }
    }

    fn draw(&self, ui: &mut Ui, notice: &Notice, area: Rect) -> Option<Act> {
        let id = notice.id;
        let corners = ui.theme.corners;
        let mut act = None;
        let response = ui.touch(("notice", id), area);
        ui.highlight(area, corners, response);
        if response.left() {
            act = Some(Act::Open(id));
        } else if response.middle() {
            act = Some(Act::Close(id));
        }
        let edge = if notice.urgent { BAD } else { ui.theme.border };
        ui.outline(area, corners, edge);

        // The app and the time.
        let middle = area.y + 19.0;
        ui.app_icon(&notice.app, (area.x + PAD + 8.0, middle), 16.0);
        let line = |x: f32, width: f32| Rect::new(area.x + x, middle - 9.0, width, 18.0);
        let time = age(notice.time, Local::now());
        let time_width = ui.text_width(&time, ui.dim(SMALL)) + 2.0;
        let end = area.w - 38.0;
        ui.text(
            line(end - time_width, time_width),
            Align::Right,
            ui.dim(SMALL),
            &time,
        );
        let start = PAD + 24.0;
        let name = line(start, end - time_width - start - 10.0);
        ui.text(name, Align::Left, ui.dim(SMALL), &notice.app.name);
        let close = Rect::new(area.right() - 32.0, middle - 12.0, 24.0, 24.0);
        if ui.small_icon_button(("close", id), close, "close") {
            act = Some(Act::Close(id));
        }

        if let Some(picture) = notice.picture.as_ref().filter(|_| notice.large) {
            let height = self.large - 10.0;
            let width = height * picture.width() as f32 / picture.height() as f32;
            let middle = area.middle().0;
            let place = Rect::new(middle - width / 2.0, area.y + TOP, width, height);
            ui.photo(place, picture.as_ref().as_ref());
            ui.outline(place, 0.0, ui.theme.border);
        } else if let Some(picture) = &notice.picture {
            let place = Rect::new(area.x + PAD, area.y + TOP + 2.0, PICTURE, PICTURE);
            ui.photo(place, picture.as_ref().as_ref());
        }
        let mut y = area.y + TOP + self.large;
        for text in &self.title {
            let line = Rect::new(area.x + self.left, y, self.width, TITLE_LINE);
            ui.text(line, Align::Left, ui.bold(TEXT + 0.5), text);
            y += TITLE_LINE;
        }
        for text in &self.text {
            let line = Rect::new(area.x + self.left, y, self.width, TEXT_LINE);
            let mut style = ui.style(TEXT);
            style.color[3] = 0xc8;
            ui.text(line, Align::Left, style, text);
            y += TEXT_LINE;
        }

        let columns = self.columns as f32;
        let width = (area.w - 2.0 * PAD - (columns - 1.0) * 6.0) / columns;
        for (index, button) in notice.buttons.iter().enumerate() {
            let x = area.x + PAD + (index % self.columns) as f32 * (width + 6.0);
            let row = (index / self.columns) as f32;
            let y = area.y + self.buttons + row * (BUTTON + 6.0);
            let place = Rect::new(x, y, width, BUTTON);
            let name = ("notice button", id, index);
            if ui.button(name, place, &button.label, Kind::Normal) {
                act = Some(Act::Button(id, button.key.clone()));
            }
        }
        act
    }
}

/// "5 min", or the time if it was longer ago.
fn age(time: DateTime<Local>, now: DateTime<Local>) -> String {
    let minutes = (now - time).num_minutes();
    match minutes {
        // The clock may have been set back.
        ..0 => time.format("%-d.%-m. %-H:%M").to_string(),
        0 => t("now", "teď").into(),
        1..60 => format!("{minutes} min"),
        _ if time.date_naive() == now.date_naive() => time.format("%-H:%M").to_string(),
        _ => time.format("%-d.%-m. %-H:%M").to_string(),
    }
}

/// Goes to the window manager and comes back with a token.
pub struct Request {
    notice: u32,
    key: String,
    click: Option<(WlSeat, u32)>,
}

impl RequestDataExt for Request {
    fn app_id(&self) -> Option<&str> {
        None
    }
    fn seat_and_serial(&self) -> Option<(&WlSeat, u32)> {
        self.click.as_ref().map(|(seat, serial)| (seat, *serial))
    }
    fn surface(&self) -> Option<&WlSurface> {
        None
    }
}

impl ActivationHandler for Taskbar {
    type RequestData = Request;

    fn new_token(&mut self, token: String, request: &Request) {
        self.use_notice(request.notice, &request.key, &token);
    }
}

delegate_activation!(Taskbar, Request);

#[cfg(test)]
mod tests {
    use super::*;
    use desktop::{apps::App, system::notifications::Action};

    fn notice(id: u32) -> Notice {
        Notice {
            id,
            app: App::unknown("test"),
            title: String::new(),
            text: String::new(),
            picture: None,
            large: false,
            file: None,
            buttons: vec![Action {
                key: "a".into(),
                label: "A".into(),
            }],
            opens: true,
            urgent: false,
            passing: false,
            resident: false,
            stays: Stays::Usual,
            time: Local::now(),
            sender: format!(":1.{id}"),
        }
    }

    fn on_screen(notices: &Notices) -> Vec<u32> {
        let cards = notices.all.iter().filter(|entry| entry.on_screen.is_some());
        cards.map(|entry| entry.notice.id).collect()
    }

    fn ids(notices: &[Notice]) -> Vec<u32> {
        notices.iter().map(|notice| notice.id).collect()
    }

    #[test]
    fn cards_go_after_their_time() {
        let mut notices = Notices::default();
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        notices.add(notice(1), true, 6.0, start);
        let mut urgent = notice(2);
        urgent.urgent = true;
        notices.add(urgent, true, 6.0, start);
        let mut passing = notice(3);
        passing.passing = true;
        passing.stays = Stays::For(Duration::from_secs(3));
        notices.add(passing, true, 6.0, start);
        assert_eq!(on_screen(&notices), [3, 2, 1]);
        assert_eq!(notices.next(), Some(after(3)));

        // The one that isn't worth keeping is gone, the others are in the list.
        assert_eq!(ids(&notices.expire(after(3))), [3]);
        assert!(notices.expire(after(6)).is_empty());
        assert_eq!(on_screen(&notices), [2]);
        assert_eq!(notices.all.len(), 2);
        assert_eq!(notices.next(), None);
    }

    #[test]
    fn cards_wait_for_the_mouse() {
        let mut notices = Notices::default();
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        notices.add(notice(1), true, 6.0, start);
        notices.hold(true, after(5));
        assert_eq!(notices.next(), None);
        notices.expire(after(20));
        assert_eq!(on_screen(&notices), [1]);
        notices.hold(false, after(20));
        assert_eq!(notices.next(), Some(after(22)));
        notices.expire(after(22));
        assert!(!notices.any_on_screen());
        assert!(notices.any_new());
        notices.see_all();
        assert!(!notices.any_new());
    }

    #[test]
    fn new_versions_replace_old_ones() {
        let mut notices = Notices::default();
        let now = Instant::now();
        for id in 1..=3 {
            notices.add(notice(id), true, 6.0, now);
        }
        let mut new = notice(2);
        new.title = "50 %".into();
        notices.add(new, true, 6.0, now);
        // It stays in its place.
        assert_eq!(on_screen(&notices), [3, 2, 1]);
        assert_eq!(notices.all[1].notice.title, "50 %");
        // One from the list comes back to the screen, at the front.
        notices.see_all();
        notices.add(notice(1), true, 6.0, now);
        assert_eq!(on_screen(&notices), [1]);
        assert_eq!(notices.all.len(), 3);
    }

    #[test]
    fn there_is_not_too_much() {
        let mut notices = Notices::default();
        let now = Instant::now();
        let mut gone = Vec::new();
        for id in 1..=MOST_IN_LIST as u32 + 2 {
            gone.extend(notices.add(notice(id), true, 6.0, now));
        }
        assert_eq!(ids(&gone), [1, 2]);
        assert_eq!(on_screen(&notices).len(), MOST_ON_SCREEN);
        // While it is quiet, one that isn't worth keeping never appears.
        let mut passing = notice(100);
        passing.passing = true;
        assert_eq!(ids(&notices.add(passing, false, 6.0, now)), [100]);
    }

    #[test]
    fn buttons_need_a_running_app() {
        let mut notices = Notices::default();
        notices.add(notice(1), true, 6.0, Instant::now());
        notices.add(notice(2), true, 6.0, Instant::now());
        notices.app_quit(":1.1");
        assert!(notices.all[1].notice.buttons.is_empty() && !notices.all[1].notice.opens);
        assert_eq!(notices.all[0].notice.buttons.len(), 1);
    }
}
