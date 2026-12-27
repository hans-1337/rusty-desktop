// SPDX-License-Identifier: GPL-3.0-only

//! The small pop-up that shows what a key just changed: the volume, the
//! brightness and so on. It lies above everything and doesn't react to the mouse.
//!
//! What is shown and played can be chosen in Settings, see `Feedback`.

use std::time::Duration;

use desktop::{
    canvas::Rect,
    config::{Cue, OsdPlace},
    lang::t,
    modules::Module,
    panels::{microphone_icon, volume_icon},
    system::{audio::Which, power},
    ui::{Align, TEXT, Ui},
};
use smithay_client_toolkit::{
    compositor::Region,
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        client::protocol::wl_output::WlOutput,
    },
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};

use crate::{Taskbar, View};

const SIZE: (f32, f32) = (260.0, 52.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Volume,
    Mute,
    Microphone,
    /// From 0.0 to 1.0.
    Brightness(f32),
    KeyboardLight(f32),
}

#[derive(Default)]
pub struct Osd {
    pub window: Option<OsdWindow>,
    timer: Option<RegistrationToken>,
}

pub struct OsdWindow {
    pub output: WlOutput,
    pub layer: LayerSurface,
    pub view: View,
    change: Change,
}

impl Taskbar {
    /// Shows and plays what is set for this change.
    pub fn changed(&mut self, change: Change) {
        let feedback = &self.config.feedback;
        let cue: &Cue = match change {
            Change::Volume => &feedback.volume,
            Change::Mute => &feedback.mute,
            Change::Microphone => &feedback.microphone,
            Change::Brightness(_) => &feedback.brightness,
            Change::KeyboardLight(_) => &feedback.keyboard_light,
        };
        self.system.sounds.play(&cue.sound, feedback.loudness);
        if cue.popup {
            self.show_change(change);
        }
    }

    fn show_change(&mut self, change: Change) {
        let bar = self.last_bar.min(self.bars.len().saturating_sub(1));
        let Some(bar) = self.bars.get(bar) else {
            return;
        };
        let (output, scale) = (bar.output.clone(), bar.view.scale);
        match &mut self.osd.window {
            Some(window) if window.output == output => {
                window.change = change;
                window.view.needs_draw = true;
            }
            _ => {
                let layer = self.create_layer(&output, Layer::Overlay, "on-screen-display");
                let (width, height) = SIZE;
                layer.set_size(width as u32, height as u32);
                // Without an edge, it is in the middle.
                match self.config.feedback.place {
                    OsdPlace::Top => layer.set_anchor(Anchor::TOP),
                    OsdPlace::Center => {}
                    OsdPlace::Bottom => layer.set_anchor(Anchor::BOTTOM),
                }
                layer.set_margin(28, 0, 28, 0);
                layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                // Clicks go to what is below it.
                if let Ok(nothing) = Region::new(&self.compositor) {
                    (layer.wl_surface()).set_input_region(Some(nothing.wl_region()));
                }
                layer.commit();
                self.osd.window = Some(OsdWindow {
                    output,
                    layer,
                    view: View::new((0.0, 0.0), scale),
                    change,
                });
            }
        }
        if let Some(timer) = self.osd.timer.take() {
            self.events.remove(timer);
        }
        let seconds = self.config.feedback.seconds.clamp(0.5, 10.0);
        let timer = Timer::from_duration(Duration::from_secs_f32(seconds));
        let added = self.events.insert_source(timer, |_, _, taskbar| {
            taskbar.osd.window = None;
            taskbar.osd.timer = None;
            TimeoutAction::Drop
        });
        self.osd.timer = added.ok();
    }

    pub fn draw_osd(&mut self, ui: &mut Ui) {
        let Some(change) = self.osd.window.as_ref().map(|window| window.change) else {
            return;
        };
        let (width, height) = ui.size();
        let panel = Rect::new(0.0, 0.0, width, height);
        let radius = (ui.theme.corners * 1.5).min(height / 2.0);
        ui.fill(panel, radius, ui.theme.background);
        ui.outline(panel, radius, ui.theme.border);

        let audio = &mut self.status.audio;
        let (icon, value, text) = match change {
            Change::Volume | Change::Mute => {
                let side = audio.side(Which::Speaker);
                let value = if side.muted { 0.0 } else { side.volume };
                let text = match side.muted {
                    true => t("Muted", "Ztlumeno").into(),
                    false => percent(side.volume),
                };
                (volume_icon(side.volume, side.muted), Some(value), text)
            }
            Change::Microphone => {
                let muted = audio.side(Which::Microphone).muted;
                let text = match muted {
                    true => t("Microphone off", "Mikrofon vypnutý"),
                    false => t("Microphone on", "Mikrofon zapnutý"),
                };
                (microphone_icon(muted), None, text.into())
            }
            Change::Brightness(value) => ("sun", Some(value), percent(value)),
            Change::KeyboardLight(value) => {
                let text = match value <= 0.0 {
                    true => t("Off", "Vypnuto").into(),
                    false => percent(value),
                };
                ("keyboard-light", Some(value), text)
            }
        };
        let middle = height / 2.0;
        ui.icon(icon, (28.0, middle), 20.0, ui.theme.text);
        let inner = Rect::new(52.0, 0.0, width - 72.0, height);
        let Some(value) = value else {
            return ui.text(inner, Align::Left, ui.style(TEXT), &text);
        };
        let space = 58.0;
        let line = Rect::new(inner.x, middle - 3.0, inner.w - space, 6.0);
        match value > 0.0 {
            true => ui.meter(line, value, ui.theme.accent),
            false => ui.fill(line, 3.0, desktop::theme::with_opacity(ui.theme.text, 0.14)),
        }
        ui.text(inner, Align::Right, ui.style(TEXT), &text);
    }

    // What the keys do

    pub fn change_volume(&mut self, by: f32) {
        let side = self.status.audio.side(Which::Speaker);
        if side.devices.is_empty() {
            return;
        }
        // On whole steps, also after somebody used the slider.
        let step = by.abs();
        let steps = side.volume / step;
        let steps = match by > 0.0 {
            true => (steps + 0.01).floor() + 1.0,
            false => (steps - 0.01).ceil() - 1.0,
        };
        side.volume = (steps * step).clamp(0.0, 1.0);
        self.system.set_volume(Which::Speaker, side.volume);
        if side.muted && by > 0.0 {
            side.muted = false;
            self.system.set_muted(Which::Speaker, false);
        }
        self.changed(Change::Volume);
        self.redraw_all();
    }

    pub fn toggle_mute(&mut self, which: Which) {
        let side = self.status.audio.side(which);
        if side.devices.is_empty() {
            return;
        }
        side.muted = !side.muted;
        let muted = side.muted;
        match which {
            Which::Microphone => {
                self.system.set_muted(which, muted);
                self.changed(Change::Microphone);
            }
            Which::Speaker if !muted => {
                self.system.set_muted(which, muted);
                self.changed(Change::Mute);
            }
            // The sound has to be heard before there is silence.
            Which::Speaker => {
                self.changed(Change::Mute);
                let sound = &self.config.feedback.mute.sound;
                let wait = if sound == "off" { 0 } else { 220 };
                let system = self.system.clone();
                let timer = Timer::from_duration(Duration::from_millis(wait));
                let added = self.events.insert_source(timer, move |_, _, taskbar| {
                    // It may be on again already.
                    if taskbar.status.audio.side(which).muted {
                        system.set_muted(which, true);
                    }
                    TimeoutAction::Drop
                });
                if added.is_err() {
                    self.system.set_muted(which, true);
                }
            }
        }
        self.redraw_all();
    }

    pub fn change_brightness(&mut self, by: f32) {
        // Another program may have changed it, so this asks again.
        let Some(now) = self.status.brightness.or_else(power::brightness) else {
            return;
        };
        let new = (now + by).clamp(0.02, 1.0);
        self.status.brightness = Some(new);
        self.system.set_brightness(new);
        self.changed(Change::Brightness(new));
        self.redraw_all();
    }

    pub fn change_keyboard_light(&mut self, brighter: bool) {
        if let Some(now) = power::change_keyboard_light(brighter) {
            self.changed(Change::KeyboardLight(now));
        }
    }

    /// It opens again in the right place the next time.
    pub fn close_osd(&mut self) {
        self.osd.window = None;
    }

    /// Whether the taskbar looks after the sound for this.
    pub fn plays_on_taskbar(&self) -> bool {
        self.config.feedback.on_taskbar && self.is_built_in(Module::Taskbar)
    }
}

fn percent(value: f32) -> String {
    format!("{} %", (value * 100.0).round())
}
