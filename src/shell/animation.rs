// SPDX-License-Identifier: GPL-3.0-only

//! How windows and menus appear and disappear, and how long everything takes.
//! The Settings app writes this into "animations", see `AnimationConfig`.

use std::{
    sync::{Mutex, RwLock},
    time::{Duration, Instant},
};

pub use cosmic_comp_config::{AnimationConfig, AnimationStyle};
use keyframe::{
    ease,
    functions::{EaseInCubic, EaseOutCubic},
};
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    reexports::wayland_server::protocol::wl_surface::WlSurface, wayland::compositor::with_states,
};

/// The settings. They are needed in many places, also by the threads that draw.
static CONFIG: RwLock<Option<AnimationConfig>> = RwLock::new(None);
/// Until when a menu is still opening.
static BUSY_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

const WINDOW: Duration = Duration::from_millis(180);
const MENU: Duration = Duration::from_millis(160);
const LOCK: Duration = Duration::from_millis(380);

pub fn configure(config: AnimationConfig) {
    *CONFIG.write().unwrap() = Some(config);
}

fn config() -> AnimationConfig {
    CONFIG.read().unwrap().unwrap_or_default()
}

/// The time for an animation that takes `usual` by default. Never zero, as
/// others divide by it.
fn scaled(usual: Duration, on: bool) -> Duration {
    let config = config();
    if !config.enabled || !on {
        return Duration::from_millis(1);
    }
    (usual * 100 / config.speed.clamp(20, 500)).max(Duration::from_millis(1))
}

/// For windows that move or change their size, and for switching desktops.
pub fn moving() -> Duration {
    scaled(Duration::from_millis(200), config().move_windows)
}

pub fn minimizing() -> Duration {
    scaled(Duration::from_millis(320), config().minimize)
}

/// Something that opens or closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Window,
    Menu,
    Lock,
}

impl Kind {
    pub fn style(self) -> AnimationStyle {
        let config = config();
        match self {
            _ if !config.enabled => AnimationStyle::None,
            Kind::Window => config.windows,
            Kind::Menu => config.menus,
            Kind::Lock => config.lock,
        }
    }

    pub fn duration(self) -> Duration {
        let on = self.style() != AnimationStyle::None;
        match self {
            Kind::Window => scaled(WINDOW, on),
            Kind::Menu => scaled(MENU, on),
            Kind::Lock => scaled(LOCK, on),
        }
    }

    /// How it looks a while after it started to open.
    pub fn opening(self, since: Duration) -> Step {
        let progress = since.as_secs_f64() / self.duration().as_secs_f64();
        let progress = ease(EaseOutCubic, 0.0, 1.0, progress.min(1.0));
        self.step(progress, true)
    }

    /// The same after it started to close.
    pub fn closing(self, since: Duration) -> Step {
        let progress = since.as_secs_f64() / self.duration().as_secs_f64();
        let progress = match self {
            // Slow at the end: this is large and shows what is behind it.
            Kind::Lock => ease(EaseOutCubic, 1.0, 0.0, progress.min(1.0)),
            _ => ease(EaseInCubic, 1.0, 0.0, progress.min(1.0)),
        };
        self.step(progress, false)
    }

    /// `there`: 0.0 is gone, 1.0 is completely there.
    fn step(self, there: f64, opening: bool) -> Step {
        let missing = 1.0 - there;
        let alpha = there as f32;
        let still = Step {
            alpha,
            scale: 1.0,
            shift: 0.0,
        };
        match self.style() {
            AnimationStyle::None => Step {
                alpha: 1.0,
                ..still
            },
            AnimationStyle::Fade => still,
            AnimationStyle::Zoom if self == Kind::Lock => Step {
                scale: 1.0 + 0.12 * missing,
                ..still
            },
            AnimationStyle::Zoom => Step {
                scale: 1.0 - 0.08 * missing,
                ..still
            },
            AnimationStyle::Slide if self == Kind::Lock => Step {
                // The whole screen, like a curtain.
                alpha: 1.0,
                shift: missing,
                ..still
            },
            AnimationStyle::Slide => Step {
                shift: missing,
                ..still
            },
            AnimationStyle::Bounce => {
                // A bit too large for a moment.
                let extra = match opening {
                    true => (there * std::f64::consts::PI).sin() * 0.04,
                    false => 0.0,
                };
                Step {
                    alpha: (there as f32 * 1.6).min(1.0),
                    scale: 1.0 - 0.2 * missing + extra,
                    ..still
                }
            }
        }
    }
}

/// One moment of an animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub alpha: f32,
    pub scale: f64,
    /// How far away it is, from 0.0 to 1.0. What that means depends on the kind.
    pub shift: f64,
}

/// When nothing moves.
pub const THERE: Step = Step {
    alpha: 1.0,
    scale: 1.0,
    shift: 0.0,
};

/// How far windows and menus slide, in logical pixels.
pub const SLIDE: f64 = 36.0;

/// When the menu could be seen for the first time.
struct FirstSeen(Mutex<Option<Instant>>);

/// The moment that a menu is in, if it is still opening. Also makes sure that
/// the next picture is drawn.
pub fn opening_menu(surface: &WlSurface) -> Option<Step> {
    let kind = Kind::Menu;
    if kind.style() == AnimationStyle::None
        || !with_renderer_surface_state(surface, |state| state.buffer().is_some())?
    {
        return None;
    }
    let now = Instant::now();
    let start = with_states(surface, |states| {
        let seen = states
            .data_map
            .get_or_insert_threadsafe(|| FirstSeen(Mutex::new(None)));
        *seen.0.lock().unwrap().get_or_insert(now)
    });
    let since = now.duration_since(start);
    let duration = kind.duration();
    if since >= duration {
        return None;
    }
    let mut busy = BUSY_UNTIL.lock().unwrap();
    // A bit longer, so that the last picture is the finished one.
    let end = start + duration + Duration::from_millis(50);
    *busy = Some(busy.map_or(end, |old| old.max(end)));
    Some(kind.opening(since))
}

pub fn menus_are_opening() -> bool {
    let mut busy = BUSY_UNTIL.lock().unwrap();
    *busy = busy.filter(|end| Instant::now() < *end);
    busy.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test, because the settings are shared.
    #[test]
    fn steps() {
        for style in [
            AnimationStyle::Fade,
            AnimationStyle::Zoom,
            AnimationStyle::Slide,
            AnimationStyle::Bounce,
        ] {
            configure(AnimationConfig {
                windows: style,
                menus: style,
                lock: style,
                speed: 200,
                ..Default::default()
            });
            for kind in [Kind::Window, Kind::Menu, Kind::Lock] {
                let end = kind.opening(Duration::from_secs(1));
                assert!((end.scale - 1.0).abs() < 1e-6 && end.alpha == 1.0 && end.shift == 0.0);
                assert_eq!(kind.closing(Duration::ZERO), THERE);
                let gone = kind.closing(Duration::from_secs(1));
                assert!(gone.alpha == 0.0 || gone.shift == 1.0);
            }
        }
        assert_eq!(Kind::Window.duration(), WINDOW / 2);
        assert_eq!(moving(), Duration::from_millis(100));
        configure(AnimationConfig {
            enabled: false,
            ..Default::default()
        });
        assert_eq!(Kind::Menu.style(), AnimationStyle::None);
        assert_eq!(minimizing(), Duration::from_millis(1));
        configure(AnimationConfig::default());
    }
}
