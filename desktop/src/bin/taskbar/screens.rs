// SPDX-License-Identifier: GPL-3.0-only

//! Which monitor is the main one, and where each of them is.

use desktop::canvas::Rect;
use smithay_client_toolkit::reexports::client::protocol::wl_output::WlOutput;

use crate::Taskbar;

impl Taskbar {
    /// The plug of a monitor, like "DP-1".
    pub fn output_name(&self, output: &WlOutput) -> String {
        let info = self.outputs.info(output);
        info.and_then(|info| info.name).unwrap_or_default()
    }

    /// Where a monitor is among the others.
    pub fn screen_area(&self, output: &WlOutput) -> Rect {
        let info = self.outputs.info(output);
        let place = info.as_ref().and_then(|info| info.logical_position);
        let size = info.as_ref().and_then(|info| info.logical_size);
        let ((x, y), (w, h)) = (place.unwrap_or_default(), size.unwrap_or_default());
        Rect::new(x as f32, y as f32, w as f32, h as f32)
    }

    /// The bar on the monitor from the settings.
    fn chosen_bar(&self) -> Option<usize> {
        let main = &self.config.displays.main;
        (self.bars.iter())
            .position(|bar| !main.is_empty() && self.output_name(&bar.output) == *main)
    }

    /// The bar on the main monitor. Without a choice, it is the one on the left:
    /// that doesn't depend on which was switched on first.
    pub fn main_bar(&self) -> Option<usize> {
        let first = || {
            let corner = |index: &usize| {
                let area = self.screen_area(&self.bars[*index].output);
                (area.x as i32, area.y as i32)
            };
            (0..self.bars.len()).min_by_key(corner)
        };
        self.chosen_bar().or_else(first)
    }

    /// Where something opens that has no place of its own: on the main monitor,
    /// or else where the mouse was last.
    pub fn bar_in_use(&self) -> usize {
        let last = self.last_bar.min(self.bars.len().saturating_sub(1));
        self.chosen_bar().unwrap_or(last)
    }
}
