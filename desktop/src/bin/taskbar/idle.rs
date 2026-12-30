// SPDX-License-Identifier: GPL-3.0-only

//! When nobody uses the computer: turns the screens off, locks, and sleeps. The
//! window manager tells how long nothing was touched. It doesn't count while a
//! video plays, as video players ask for that.

use std::{
    env,
    io::{BufRead, BufReader},
    os::unix::process::{CommandExt, ExitStatusExt},
    process::{Command, Stdio},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::Duration,
};

use desktop::{
    config::Waits,
    modules::Module,
    system::{
        run,
        sleep::{self, News},
    },
};
use smithay_client_toolkit::reexports::{
    calloop::timer::{TimeoutAction, Timer},
    client::{Connection, Dispatch, QueueHandle, globals::GlobalList, protocol::wl_seat::WlSeat},
    protocols::ext::idle_notify::v1::client::{
        ext_idle_notification_v1::{self, ExtIdleNotificationV1},
        ext_idle_notifier_v1::{self, ExtIdleNotifierV1},
    },
    protocols_wlr::output_power_management::v1::client::{
        zwlr_output_power_manager_v1::{self, ZwlrOutputPowerManagerV1},
        zwlr_output_power_v1::{self, Mode, ZwlrOutputPowerV1},
    },
};

use crate::Taskbar;

/// Rusty Lock ends like this if the screen is locked already.
const ALREADY_LOCKED: i32 = 3;
/// Other lock screens don't tell when they are ready. They get this long.
const LOCK_TIME: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    ScreenOff,
    Lock,
    Sleep,
}

pub struct Idle {
    notifier: Option<ExtIdleNotifierV1>,
    power: Option<ZwlrOutputPowerManagerV1>,
    /// One for each thing that should happen, and whether it did.
    waiting: Vec<(Task, ExtIdleNotificationV1, bool)>,
    /// What they were made for.
    waits: Option<(Waits, WlSeat)>,
    cover: Cover,
}

impl Idle {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<Taskbar>) -> Self {
        Idle {
            notifier: globals.bind(qh, 1..=1, ()).ok(),
            power: globals.bind(qh, 1..=1, ()).ok(),
            waiting: Vec::new(),
            waits: None,
            cover: Cover::default(),
        }
    }
}

impl Taskbar {
    /// Called when the settings or the power cable may have changed.
    pub fn update_idle(&mut self) {
        let (Some(notifier), Some(seat)) = (&self.idle.notifier, &self.seat) else {
            return;
        };
        let plugged_in = (self.status.battery.as_ref()).is_none_or(|b| b.is_plugged_in());
        let mut waits = match plugged_in {
            true => self.config.idle.plugged_in,
            false => self.config.idle.on_battery,
        };
        if Module::Lock.command(&self.config.modules).is_none() {
            waits.lock = 0;
        }
        let new = Some((waits, seat.clone()));
        if self.idle.waits == new {
            return;
        }
        for (_, notification, _) in self.idle.waiting.drain(..) {
            notification.destroy();
        }
        // For tests, a "minute" can be shorter.
        let minute = env::var("DESKTOP_TEST_MINUTE").ok();
        let minute = minute
            .and_then(|minute| minute.parse().ok())
            .unwrap_or(60_000);
        for (task, minutes) in [
            (Task::ScreenOff, waits.screen_off),
            (Task::Lock, waits.lock),
            (Task::Sleep, waits.sleep),
        ] {
            if minutes > 0 {
                let time = minutes.saturating_mul(minute);
                let notification = notifier.get_idle_notification(time, seat, &self.qh, task);
                self.idle.waiting.push((task, notification, false));
            }
        }
        self.idle.waits = new;
    }

    fn time_is_up(&mut self, task: Task) {
        match task {
            Task::ScreenOff => self.power_screens(Mode::Off),
            Task::Lock => self.lock::<()>(None),
            Task::Sleep => self.sleep_when_allowed(),
        }
    }

    /// Something may forbid it at the moment, so it is tried again until
    /// somebody uses the computer.
    fn sleep_when_allowed(&mut self) {
        if self.go_to_sleep() {
            return;
        }
        let timer = Timer::from_duration(Duration::from_secs(60));
        let added = self.events.insert_source(timer, |_, _, taskbar| {
            let still =
                (taskbar.idle.waiting.iter()).any(|(task, _, up)| *task == Task::Sleep && *up);
            match still && !taskbar.go_to_sleep() {
                true => TimeoutAction::ToDuration(Duration::from_secs(60)),
                false => TimeoutAction::Drop,
            }
        });
        if let Err(err) = added {
            eprintln!("Couldn't wait: {err}");
        }
    }

    fn go_to_sleep(&mut self) -> bool {
        if env::var_os("DESKTOP_TEST").is_some() {
            eprintln!("Test window: the computer would sleep now");
            return true;
        }
        if sleep::is_forbidden() {
            return false;
        }
        self.system.task(|| run("systemctl", &["suspend"]));
        true
    }

    /// The window manager turns them on again as soon as somebody touches
    /// anything, even if the taskbar has crashed meanwhile.
    fn power_screens(&self, mode: Mode) {
        let Some(manager) = &self.idle.power else {
            return;
        };
        for output in self.outputs.outputs() {
            let power = manager.get_output_power(&output, &self.qh, ());
            power.set_mode(mode);
            power.destroy();
        }
    }

    pub fn sleep_news(&mut self, news: News) {
        match news {
            News::Lock => self.lock::<()>(None),
            News::Soon(delay) if self.config.idle.lock_before_sleep => self.lock(delay),
            // Dropping the delay lets the computer sleep.
            News::Soon(_) => {}
        }
    }

    /// Starts the lock screen. `delay` is kept until nothing can be seen anymore.
    pub fn lock<T: Send + 'static>(&mut self, delay: Option<T>) {
        let Some(command) = Module::Lock.command(&self.config.modules) else {
            return;
        };
        let cover = self.idle.cover.clone();
        if cover.start() {
            self.close_popup();
            let cover = cover.clone();
            thread::spawn(move || {
                keep_locked(&command, &cover);
                cover.set(Covered::No);
            });
        }
        // Also if somebody locked the screen just before that.
        if let Some(delay) = delay {
            thread::spawn(move || {
                if cover.wait(LOCK_TIME) != Covered::Yes {
                    eprintln!("The lock screen wasn't there before the computer went to sleep");
                }
                drop(delay);
            });
        }
    }
}

/// Whether the lock screen hides the desktop already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Covered {
    #[default]
    No,
    /// It is on its way.
    Soon,
    Yes,
}

/// The same, for several threads.
#[derive(Clone, Default)]
pub struct Cover(Arc<(Mutex<Covered>, Condvar)>);

impl Cover {
    fn state(&self) -> MutexGuard<'_, Covered> {
        self.0.0.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    /// Returns false if the lock screen is running already.
    fn start(&self) -> bool {
        let mut state = self.state();
        let new = *state == Covered::No;
        if new {
            *state = Covered::Soon;
        }
        new
    }

    fn set(&self, covered: Covered) {
        *self.state() = covered;
        self.0.1.notify_all();
    }

    /// Until it isn't on its way anymore, or until `time` is over.
    fn wait(&self, time: Duration) -> Covered {
        let coming = |state: &mut Covered| *state == Covered::Soon;
        let result = self.0.1.wait_timeout_while(self.state(), time, coming);
        *result.unwrap_or_else(|broken| broken.into_inner()).0
    }
}

/// Runs the lock screen until somebody unlocks. If it crashes, the screen stays
/// locked, but nobody could type a password. So then it starts again.
fn keep_locked(command: &str, cover: &Cover) {
    loop {
        // It goes on without the taskbar, and doesn't belong to its programs.
        let child = Command::new("sh")
            .args(["-c", command])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(err) => return eprintln!("Couldn't lock the screen: {err}"),
        };
        let mut told = false;
        if let Some(output) = child.stdout.take() {
            // Rusty Lock writes "locked" when it covers all screens.
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if line == "locked" {
                    told = true;
                    cover.set(Covered::Yes);
                }
            }
        }
        let Ok(status) = child.wait() else { return };
        let crashed = status.signal().is_some() || told;
        if status.success() || status.code() == Some(ALREADY_LOCKED) || !crashed {
            return;
        }
        eprintln!("The lock screen crashed ({status}), starting it again");
        thread::sleep(Duration::from_millis(500));
    }
}

impl Dispatch<ExtIdleNotificationV1, Task> for Taskbar {
    fn event(
        taskbar: &mut Self,
        notification: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        task: &Task,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let up = matches!(event, ext_idle_notification_v1::Event::Idled);
        let waiting = &mut taskbar.idle.waiting;
        // Not one from before the settings changed.
        let Some(entry) = waiting.iter_mut().find(|(_, own, _)| own == notification) else {
            return;
        };
        entry.2 = up;
        match task {
            _ if up => taskbar.time_is_up(*task),
            Task::ScreenOff => taskbar.power_screens(Mode::On),
            Task::Lock | Task::Sleep => {}
        }
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for Taskbar {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotifierV1,
        _: ext_idle_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrOutputPowerManagerV1, ()> for Taskbar {
    fn event(
        _: &mut Self,
        _: &ZwlrOutputPowerManagerV1,
        _: zwlr_output_power_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrOutputPowerV1, ()> for Taskbar {
    fn event(
        _: &mut Self,
        _: &ZwlrOutputPowerV1,
        _: zwlr_output_power_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_waits_for_the_lock_screen() {
        let cover = Cover::default();
        assert!(cover.start());
        assert!(!cover.start(), "only one at a time");
        let other = cover.clone();
        let sleeping = thread::spawn(move || other.wait(Duration::from_secs(20)));
        cover.set(Covered::Yes);
        assert_eq!(sleeping.join().unwrap(), Covered::Yes);
        // Later delays don't have to wait at all.
        assert_eq!(cover.wait(Duration::ZERO), Covered::Yes);
        cover.set(Covered::No);
        assert!(cover.start());
        assert_eq!(cover.wait(Duration::from_millis(5)), Covered::Soon);
    }
}
