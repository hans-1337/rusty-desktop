// SPDX-License-Identifier: GPL-3.0-only

//! The touchscreen. A finger does the same as a mouse: this turns what it does
//! into messages of a mouse, so that nothing else has to know about it.
//!
//! - A tap is a click.
//! - Holding still is a right click.
//! - Moving scrolls, and goes on for a moment after letting go. Sliders and
//!   things that can be carried around follow the finger instead.

use std::time::{Duration, Instant};

use smithay_client_toolkit::{
    reexports::{
        calloop::{
            LoopHandle, RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        client::protocol::{wl_surface::WlSurface, wl_touch::WlTouch},
    },
    seat::pointer::{AxisScroll, BTN_LEFT, BTN_RIGHT, PointerEvent, PointerEventKind},
};

use crate::ui::Memory;

/// How long to hold still for a right click.
const HOLD: Duration = Duration::from_millis(550);
/// A finger never holds completely still, so this many pixels don't count.
const SHAKY: f64 = 10.0;

#[derive(Default)]
pub struct Touch {
    pub device: Option<WlTouch>,
    finger: Option<Finger>,
}

/// The first one that touches. Others don't count.
struct Finger {
    id: i32,
    surface: WlSurface,
    start: (f64, f64),
    position: (f64, f64),
    /// The number of its first message.
    serial: u32,
    does: Does,
    /// Pixels per second, while it scrolls.
    speed: f64,
    moved: Instant,
    /// Becomes a right click.
    timer: Option<RegistrationToken>,
}

#[derive(Clone, Copy, PartialEq)]
enum Does {
    /// It is too early to tell.
    Press,
    Carry,
    Scroll,
    /// It was a right click, the rest doesn't matter.
    Nothing,
}

/// A program that can be touched, see `handle_touch!`.
pub trait Touched: Sized + 'static {
    fn touch(&mut self) -> &mut Touch;
    fn loop_handle(&self) -> LoopHandle<'static, Self>;
    /// What is at this place remembers its controls here.
    fn memory(&mut self, surface: &WlSurface) -> Option<&mut Memory>;
    fn mouse_event(&mut self, event: &PointerEvent);
}

fn send(app: &mut impl Touched, surface: &WlSurface, position: (f64, f64), kind: PointerEventKind) {
    app.mouse_event(&PointerEvent {
        surface: surface.clone(),
        position,
        kind,
    });
}

pub fn down<T: Touched>(app: &mut T, serial: u32, surface: WlSurface, id: i32, at: (f64, f64)) {
    if app.touch().finger.is_some() {
        return;
    }
    let timer = Timer::from_duration(HOLD);
    let timer = app.loop_handle().insert_source(timer, move |_, _, app| {
        hold(app);
        TimeoutAction::Drop
    });
    if let Some(memory) = app.memory(&surface) {
        memory.stop_scrolling();
    }
    app.touch().finger = Some(Finger {
        id,
        surface: surface.clone(),
        start: at,
        position: at,
        serial,
        does: Does::Press,
        speed: 0.0,
        moved: Instant::now(),
        timer: timer.ok(),
    });
    // The button only goes down when it is clear that nobody wants to scroll.
    send(app, &surface, at, PointerEventKind::Motion { time: 0 });
}

fn press(app: &mut impl Touched, surface: &WlSurface, at: (f64, f64), button: u32, serial: u32) {
    let press = PointerEventKind::Press {
        time: 0,
        button,
        serial,
    };
    send(app, surface, at, press);
}

fn release(app: &mut impl Touched, surface: &WlSurface, at: (f64, f64), button: u32, serial: u32) {
    let release = PointerEventKind::Release {
        time: 0,
        button,
        serial,
    };
    send(app, surface, at, release);
}

pub fn motion<T: Touched>(app: &mut T, id: i32, at: (f64, f64)) {
    let Some(finger) = app.touch().finger.as_mut().filter(|finger| finger.id == id) else {
        return;
    };
    let surface = finger.surface.clone();
    if finger.does == Does::Press {
        let (x, y) = (at.0 - finger.start.0, at.1 - finger.start.1);
        if x.hypot(y) < SHAKY {
            return;
        }
        let start = finger.start;
        let serial = finger.serial;
        // From here on, so that nothing jumps.
        finger.position = at;
        finger.moved = Instant::now();
        let timer = finger.timer.take();
        let carries =
            (app.memory(&surface)).is_some_and(|memory| memory.carries(x.abs() > y.abs()));
        if let Some(finger) = &mut app.touch().finger {
            finger.does = if carries { Does::Carry } else { Does::Scroll };
        }
        if let Some(timer) = timer {
            app.loop_handle().remove(timer);
        }
        if carries {
            press(app, &surface, start, BTN_LEFT, serial);
        }
    }
    let Some(finger) = &mut app.touch().finger else {
        return;
    };
    match finger.does {
        Does::Carry => {
            finger.position = at;
            send(app, &surface, at, PointerEventKind::Motion { time: 0 });
        }
        Does::Scroll => {
            let pixels = finger.position.1 - at.1;
            let now = Instant::now();
            let seconds = (now - finger.moved).as_secs_f64().max(0.001);
            // Mostly the latest speed, but one odd message shouldn't matter.
            let part = (seconds / 0.03).min(1.0);
            finger.speed += (pixels / seconds - finger.speed) * part;
            finger.moved = now;
            finger.position = at;
            // The mouse stays where the finger came down: in what it scrolls.
            let start = finger.start;
            let scroll = PointerEventKind::Axis {
                time: 0,
                horizontal: AxisScroll::default(),
                vertical: AxisScroll {
                    absolute: pixels,
                    ..Default::default()
                },
                source: None,
            };
            send(app, &surface, start, scroll);
        }
        Does::Press | Does::Nothing => {}
    }
}

pub fn up<T: Touched>(app: &mut T, serial: u32, id: i32) {
    let Some(finger) = app.touch().finger.take_if(|finger| finger.id == id) else {
        return;
    };
    if let Some(timer) = finger.timer {
        app.loop_handle().remove(timer);
    }
    match finger.does {
        Does::Press => {
            press(app, &finger.surface, finger.start, BTN_LEFT, finger.serial);
            release(app, &finger.surface, finger.start, BTN_LEFT, serial);
        }
        Does::Carry => release(app, &finger.surface, finger.position, BTN_LEFT, serial),
        // Not if it stopped before it let go.
        Does::Scroll if finger.moved.elapsed() < Duration::from_millis(60) => {
            if let Some(memory) = app.memory(&finger.surface) {
                memory.keep_scrolling(finger.speed as f32);
            }
        }
        Does::Scroll | Does::Nothing => {}
    }
    // Nothing is below the finger anymore.
    let leave = PointerEventKind::Leave { serial };
    send(app, &finger.surface, finger.position, leave);
}

/// The window manager uses the touch for something else.
pub fn cancel<T: Touched>(app: &mut T) {
    let Some(finger) = app.touch().finger.take() else {
        return;
    };
    if let Some(timer) = finger.timer {
        app.loop_handle().remove(timer);
    }
    if finger.does == Does::Carry {
        // Outside of everything, so it isn't dropped anywhere.
        release(app, &finger.surface, (-1000.0, -1000.0), BTN_LEFT, 0);
    }
    let leave = PointerEventKind::Leave { serial: 0 };
    send(app, &finger.surface, finger.position, leave);
}

fn hold(app: &mut impl Touched) {
    let Some(finger) = &mut app.touch().finger else {
        return;
    };
    finger.does = Does::Nothing;
    finger.timer = None;
    let (surface, at, serial) = (finger.surface.clone(), finger.start, finger.serial);
    press(app, &surface, at, BTN_RIGHT, serial);
    release(app, &surface, at, BTN_RIGHT, serial);
}

/// Connects a program with the touchscreen.
#[macro_export]
macro_rules! handle_touch {
    ($app: ty) => {
        impl smithay_client_toolkit::seat::touch::TouchHandler for $app {
            fn down(
                &mut self,
                _: &Connection,
                _: &QueueHandle<Self>,
                _: &WlTouch,
                serial: u32,
                _: u32,
                surface: WlSurface,
                id: i32,
                position: (f64, f64),
            ) {
                $crate::touch::down(self, serial, surface, id, position);
            }

            fn up(
                &mut self,
                _: &Connection,
                _: &QueueHandle<Self>,
                _: &WlTouch,
                serial: u32,
                _: u32,
                id: i32,
            ) {
                $crate::touch::up(self, serial, id);
            }

            fn motion(
                &mut self,
                _: &Connection,
                _: &QueueHandle<Self>,
                _: &WlTouch,
                _: u32,
                id: i32,
                position: (f64, f64),
            ) {
                $crate::touch::motion(self, id, position);
            }

            fn shape(
                &mut self,
                _: &Connection,
                _: &QueueHandle<Self>,
                _: &WlTouch,
                _: i32,
                _: f64,
                _: f64,
            ) {
            }

            fn orientation(
                &mut self,
                _: &Connection,
                _: &QueueHandle<Self>,
                _: &WlTouch,
                _: i32,
                _: f64,
            ) {
            }

            fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch) {
                $crate::touch::cancel(self);
            }
        }

        smithay_client_toolkit::delegate_touch!($app);
    };
}
