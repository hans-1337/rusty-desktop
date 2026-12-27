// SPDX-License-Identifier: GPL-3.0-only

//! Shows the wallpapers that move. `live.rs` of the library draws them.
//!
//! A picture is only made when the screen is ready for it and its time has come.
//! While windows cover the wallpaper, the window manager hardly ever asks for
//! one, so it costs nothing then.

use std::time::{Duration, Instant};

use desktop::live::{Frame, Player, is_live};
use smithay_client_toolkit::{
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        client::{
            QueueHandle, delegate_noop,
            protocol::{wl_shm, wl_surface::WlSurface},
        },
        protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
    },
    shell::WaylandSurface,
    shm::slot::SlotPool,
};

use crate::{Taskbar, Wallpaper};

/// What a wallpaper needs to move.
pub struct Moving {
    /// An older one may still send a picture.
    id: u64,
    player: Player,
    pool: SlotPool,
    /// Makes the small picture as large as the screen.
    viewport: WpViewport,
    /// Drawn, but the screen isn't ready for it yet.
    next: Option<Frame>,
    pub waiting: bool,
    last: Instant,
    /// It stands still, because the computer runs on battery.
    paused: bool,
}

impl Drop for Moving {
    fn drop(&mut self) {
        self.viewport.destroy();
    }
}

impl Moving {
    fn show(&mut self, qh: &QueueHandle<Taskbar>, surface: &WlSurface) -> bool {
        if self.waiting {
            return false;
        }
        let Some(frame) = self.next.take() else {
            return false;
        };
        let (width, height) = (frame.width as i32, frame.height as i32);
        let format = wl_shm::Format::Xrgb8888;
        let Ok((buffer, canvas)) = self.pool.create_buffer(width, height, width * 4, format) else {
            return false;
        };
        canvas.copy_from_slice(&frame.pixels);
        surface.set_buffer_scale(1);
        surface.damage_buffer(0, 0, width, height);
        if buffer.attach_to(surface).is_err() {
            return false;
        }
        surface.frame(qh, surface.clone());
        surface.commit();
        self.waiting = true;
        self.last = Instant::now();
        if !self.paused {
            // The next one can be drawn while this one is on the screen.
            self.player.ask(frame.pixels);
        }
        true
    }
}

impl Taskbar {
    /// Starts or stops the movement on one screen. Tells whether it moves.
    pub fn move_wallpaper(&mut self, index: usize) -> bool {
        let look = &self.config.look;
        let wallpaper = &mut self.wallpapers[index];
        // The old one ends first: its viewport would be in the way.
        wallpaper.moving = None;
        let Some(viewporter) = self
            .viewporter
            .as_ref()
            .filter(|_| is_live(&look.wallpaper))
        else {
            return false;
        };
        let (width, height) = (
            wallpaper.size.0 * wallpaper.scale,
            wallpaper.size.1 * wallpaper.scale,
        );
        let Ok(pool) = SlotPool::new(4096, &self.shm) else {
            return false;
        };
        self.moving_count += 1;
        let id = self.moving_count;
        let frames = self.frames.clone();
        let player = Player::start(look, width, height, move |frame| {
            frames.send((id, frame)).is_ok()
        });
        player.ask(Vec::new());
        let surface = wallpaper.layer.wl_surface();
        let viewport = viewporter.get_viewport(surface, &self.qh, ());
        viewport.set_destination(wallpaper.size.0 as i32, wallpaper.size.1 as i32);
        wallpaper.moving = Some(Moving {
            id,
            player,
            pool,
            viewport,
            next: None,
            waiting: false,
            last: Instant::now(),
            paused: false,
        });
        true
    }

    /// A player finished a picture.
    pub fn frame_ready(&mut self, id: u64, frame: Frame) {
        let fits = |wallpaper: &&mut Wallpaper| {
            (wallpaper.moving.as_ref()).is_some_and(|moving| moving.id == id)
        };
        let Some(wallpaper) = self.wallpapers.iter_mut().find(fits) else {
            return;
        };
        let Some(moving) = &mut wallpaper.moving else {
            return;
        };
        moving.next = Some(frame);
        let fps = self.config.look.live_fps.clamp(5, 60);
        let due = moving.last + Duration::from_secs(1) / fps;
        let wait = due.saturating_duration_since(Instant::now());
        let layer = wallpaper.layer.clone();
        let added = self
            .events
            .insert_source(Timer::from_duration(wait), move |_, _, taskbar| {
                taskbar.show_moving(layer.wl_surface());
                TimeoutAction::Drop
            });
        if let Err(err) = added {
            eprintln!("The wallpaper stands still: {err}");
        }
    }

    pub fn show_moving(&mut self, surface: &WlSurface) {
        let still = self.config.look.live_pause_on_battery && self.on_battery();
        let wallpaper =
            (self.wallpapers.iter_mut()).find(|wallpaper| wallpaper.layer.wl_surface() == surface);
        if let Some(moving) = wallpaper.and_then(|wallpaper| wallpaper.moving.as_mut())
            // Its time may not have come yet, if the screen was faster.
            && moving.last.elapsed() + Duration::from_millis(2)
                >= Duration::from_secs(1) / self.config.look.live_fps.clamp(5, 60)
        {
            moving.paused = still;
            moving.show(&self.qh, surface);
        }
    }

    fn on_battery(&self) -> bool {
        let battery = self.status.battery.as_ref();
        battery.is_some_and(|battery| !battery.is_plugged_in())
    }

    /// The cable was plugged in or out, or the setting changed.
    pub fn update_moving(&mut self) {
        let still = self.config.look.live_pause_on_battery && self.on_battery();
        for moving in (self.wallpapers.iter_mut()).filter_map(|it| it.moving.as_mut()) {
            if moving.paused && !still {
                moving.paused = false;
                if moving.next.is_none() {
                    moving.player.ask(Vec::new());
                }
            }
        }
    }
}

delegate_noop!(Taskbar: ignore WpViewporter);
delegate_noop!(Taskbar: ignore WpViewport);
