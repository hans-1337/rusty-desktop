// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    shell::{
        Arriving, SessionLock,
        animation::{AnimationStyle, Kind},
    },
    state::State,
    utils::prelude::*,
};
use smithay::{
    output::Output,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{Resource, protocol::wl_output::WlOutput},
    },
    utils::Size,
    wayland::session_lock::{
        LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
    },
};
use std::{collections::HashMap, time::Duration};
use tracing::warn;

/// How often to look whether the lock screen has arrived.
const ARRIVING: Duration = Duration::from_millis(50);

impl SessionLockHandler for State {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.common.session_lock_manager_state
    }

    fn lock(&mut self, locker: SessionLocker) {
        let mut shell = self.common.shell.write();

        // Reject lock if sesion lock exists and is still valid
        if let Some(session_lock) = shell.session_lock.as_ref()
            && self
                .common
                .display_handle
                .get_client(session_lock.ext_session_lock.id())
                .is_ok()
        {
            return;
        }

        let ext_session_lock = locker.ext_session_lock().clone();
        // If the last lock program crashed, the desktop must stay hidden.
        let hidden = shell.session_lock.is_some();
        let arriving = if hidden || Kind::Lock.style() == AnimationStyle::None {
            locker.lock();
            None
        } else {
            // While the screens are off, nothing else wakes the main loop. Each
            // time it runs, `Shell::update_session_lock` looks whether the lock
            // screen has arrived.
            let timer = Timer::from_duration(ARRIVING);
            let added = (self.common.event_loop_handle).insert_source(timer, |_, _, state| {
                let shell = state.common.shell.read();
                match (shell.session_lock.as_ref()).is_some_and(|lock| lock.arriving.is_some()) {
                    true => TimeoutAction::ToDuration(ARRIVING),
                    false => TimeoutAction::Drop,
                }
            });
            if let Err(err) = added {
                warn!(?err, "Failed to watch the lock screen arrive");
            }
            Some(Arriving::new(locker))
        };
        shell.closing.clear();
        shell.session_lock = Some(SessionLock {
            ext_session_lock,
            surfaces: HashMap::new(),
            arriving,
        });

        for output in shell.outputs() {
            self.backend.schedule_render(output);
        }
    }

    fn unlock(&mut self) {
        self.animate_unlocking();
        let mut shell = self.common.shell.write();
        shell.session_lock = None;

        let seats = shell.seats.iter().cloned().collect::<Vec<_>>();
        for seat in &seats {
            self.common.idle_notifier_state.notify_activity(seat);
        }

        for output in shell.outputs() {
            self.backend.schedule_render(output);
        }
    }

    fn new_surface(&mut self, lock_surface: LockSurface, wl_output: WlOutput) {
        let mut shell = self.common.shell.write();
        if let Some(session_lock) = &mut shell.session_lock
            && let Some(output) = Output::from_resource(&wl_output)
        {
            lock_surface.with_pending_state(|states| {
                let size = output.geometry().size;
                states.size = Some(Size::from((size.w as u32, size.h as u32)));
            });
            lock_surface.send_configure();
            session_lock
                .surfaces
                .insert(output.clone(), lock_surface.clone());
        }
    }
}
