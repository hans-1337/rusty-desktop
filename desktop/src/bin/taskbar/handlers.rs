// SPDX-License-Identifier: GPL-3.0-only

//! Messages from the window manager.

use cosmic_client_toolkit::{
    cosmic_protocols::{
        keyboard_layout::v1::client::zcosmic_keyboard_layout_v1::ZcosmicKeyboardLayoutV1,
        toplevel_management::v1::client::zcosmic_toplevel_manager_v1::ZcosmicToplelevelManagementCapabilitiesV1 as ManagerCapability,
    },
    keyboard_layout::KeyboardLayoutHandler,
    toplevel_info::{ToplevelInfoHandler, ToplevelInfoState},
    toplevel_management::{ToplevelManagerHandler, ToplevelManagerState},
    wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1 as WindowId,
};
use desktop::{
    handle_touch,
    touch::{self, Touch, Touched},
    ui::{Button, Input, Key, Memory},
    wayland::{button, key, scroll},
};
use smithay_client_toolkit::{
    compositor::CompositorHandler,
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, delegate_xdg_popup, delegate_xdg_shell,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::LoopHandle,
        client::{
            Connection, QueueHandle, WEnum,
            protocol::{
                wl_keyboard::WlKeyboard,
                wl_output::{Transform, WlOutput},
                wl_pointer::WlPointer,
                wl_seat::WlSeat,
                wl_surface::WlSurface,
                wl_touch::WlTouch,
            },
        },
        protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        xdg::{
            popup::{Popup as PopupSurface, PopupConfigure, PopupHandler},
            window::{Window, WindowConfigure, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler},
};

use crate::{Keyboard, Mouse, Target, Taskbar, popups::Popup};

impl Taskbar {
    fn target(&self, surface: &WlSurface) -> Option<Target> {
        for target in [Target::Flyout, Target::Popup] {
            if (self.popup_at(target)).is_some_and(|popup| popup.surface.wl_surface() == surface) {
                return Some(target);
            }
        }
        if (self.notice_window.as_ref()).is_some_and(|window| window.layer.wl_surface() == surface)
        {
            return Some(Target::Notices);
        }
        let icons = &self.icons.windows;
        if let Some(index) = (icons.iter()).position(|window| window.layer.wl_surface() == surface)
        {
            return Some(Target::Icons(index));
        }
        let widgets = &self.widgets.windows;
        if let Some(index) =
            (widgets.iter()).position(|window| window.layer.wl_surface() == surface)
        {
            return Some(Target::Widget(index));
        }
        let shots = &self.shots.windows;
        if let Some(index) = (shots.iter()).position(|window| window.layer.wl_surface() == surface)
        {
            return Some(Target::Shot(index));
        }
        if (self.osd.window.as_ref()).is_some_and(|window| window.layer.wl_surface() == surface) {
            return Some(Target::Osd);
        }
        let overview = self.overview.window.as_ref();
        if overview.is_some_and(|window| window.layer.wl_surface() == surface) {
            return Some(Target::Overview);
        }
        let bar = (self.bars.iter()).position(|bar| bar.layer.wl_surface() == surface)?;
        Some(Target::Bar(bar))
    }

    fn remove_output(&mut self, gone: impl Fn(&WlOutput, &LayerSurface) -> bool) {
        let popup_bar = self.popup.as_ref().map(|popup| popup.bar);
        if popup_bar.is_some_and(|bar| gone(&self.bars[bar].output, &self.bars[bar].layer)) {
            self.close_popup();
        }
        let count = self.bars.len();
        self.bars.retain(|bar| !gone(&bar.output, &bar.layer));
        if self.bars.len() != count {
            // The pop-up knows its bar by the position in the list.
            self.close_popup();
        }
        let mut windows = self.icons.windows.iter();
        if windows.any(|window| gone(&window.output, &window.layer)) {
            // Its menu can't stay without it. The icons go to another screen.
            self.close_popup();
            self.icons.close_windows();
        }
        let window = self.notice_window.as_ref();
        if window.is_some_and(|window| gone(&window.output, &window.layer)) {
            // It opens again on another screen.
            self.notice_window = None;
            if !self.bars.is_empty() {
                self.notices_changed();
            }
        }
        let window = self.osd.window.as_ref();
        if window.is_some_and(|window| gone(&window.output, &window.layer)) {
            self.osd.window = None;
        }
        let window = self.overview.window.as_ref();
        if window.is_some_and(|window| gone(&window.output, &window.layer)) {
            self.close_overview();
        }
        let windows = &mut self.shots.windows;
        windows.retain(|window| !gone(&window.output, &window.layer));
        // The rest opens again on another screen.
        let windows = &mut self.widgets.windows;
        windows.retain(|window| !gone(&window.output, &window.layer));
        self.wallpapers
            .retain(|wallpaper| !gone(&wallpaper.output, &wallpaper.layer));
    }

    fn key(&mut self, event: &KeyEvent) {
        if !self.shots.windows.is_empty() {
            return self.screenshot_key(event.keysym);
        }
        if self.overview.window.is_some() {
            return self.overview_key(event.keysym);
        }
        let Some(popup) = &self.popup else {
            if self.icons.has_keyboard {
                self.icons_key(event);
            }
            return;
        };
        if event.keysym == Keysym::Escape && self.flyout.is_some() {
            self.close_flyout();
            return;
        }
        if event.keysym == Keysym::Escape && popup.kind != Popup::Start {
            return self.close_popup();
        }
        let (key, text) = key(event, self.control);
        if key.is_some() || !text.is_empty() {
            let input = Input {
                key,
                text,
                ..Default::default()
            };
            self.run(Target::Popup, input);
        }
        if key == Some(Key::Escape) {
            self.redraw_all();
        }
    }
}

impl Touched for Taskbar {
    fn touch(&mut self) -> &mut Touch {
        &mut self.touch
    }

    fn loop_handle(&self) -> LoopHandle<'static, Self> {
        self.events.clone()
    }

    fn memory(&mut self, surface: &WlSurface) -> Option<&mut Memory> {
        let target = self.target(surface)?;
        Some(&mut self.view(target)?.memory)
    }

    /// Also for a finger, which works like a mouse.
    fn mouse_event(&mut self, event: &PointerEvent) {
        if let PointerEventKind::Enter { serial } = event.kind
            && let Some(cursor) = self.mouse.as_ref().and_then(|mouse| mouse.cursor.as_ref())
        {
            let choosing = matches!(self.target(&event.surface), Some(Target::Shot(_)));
            cursor.set_shape(
                serial,
                match choosing {
                    true => Shape::Crosshair,
                    false => Shape::Default,
                },
            );
        }
        if let PointerEventKind::Press { serial, .. } = event.kind {
            self.serial = serial;
        }
        let Some(target) = self.target(&event.surface) else {
            match event.kind {
                PointerEventKind::Press { .. } => self.close_popup(),
                PointerEventKind::Release { button: code, .. }
                    if button(code) == Some(Button::Right) =>
                {
                    let layer = (self.wallpapers.iter())
                        .map(|wallpaper| wallpaper.layer.clone())
                        .find(|layer| *layer.wl_surface() == event.surface);
                    if let Some(layer) = layer {
                        let (x, y) = event.position;
                        self.open_desktop_menu(&layer, (x as f32, y as f32));
                    }
                }
                _ => {}
            }
            return;
        };
        if let Target::Bar(index) = target {
            self.last_bar = index;
        }
        let on_desktop = matches!(target, Target::Icons(_) | Target::Widget(_));
        if on_desktop && matches!(event.kind, PointerEventKind::Press { .. }) {
            self.close_popup();
            if let Target::Icons(index) = target {
                self.icons.in_use = index;
            }
        }
        if let Target::Widget(index) = target
            && self.hold_widget(index, event)
        {
            return;
        }
        let Some(view) = self.view(target) else {
            return;
        };
        let zoom = view.zoom;
        let position = match event.kind {
            PointerEventKind::Leave { .. } => None,
            _ => Some((
                event.position.0 as f32 / zoom,
                event.position.1 as f32 / zoom,
            )),
        };
        view.needs_draw |= view.memory.move_mouse(position) || view.memory.moving;

        // What is chosen follows the mouse, also where nothing else changes.
        if matches!(target, Target::Shot(_)) {
            view.needs_draw = true;
        }
        if target == Target::Notices {
            self.hold_notices(position.is_some());
        }

        let mut input = Input::default();
        match &event.kind {
            PointerEventKind::Press { button: code, .. } => input.press = button(*code),
            PointerEventKind::Release { button: code, .. } => input.release = button(*code),
            PointerEventKind::Axis { vertical, .. } => {
                let (pixels, wheel) = scroll(vertical);
                if pixels != 0.0
                    && let Some(view) = self.view(target)
                {
                    view.memory.scroll(pixels, wheel);
                    view.needs_draw = true;
                }
            }
            _ => return,
        }
        if input.press.is_some() || input.release.is_some() {
            self.run(target, input);
        }
    }
}

impl PointerHandler for Taskbar {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            self.mouse_event(event);
        }
    }
}

impl KeyboardHandler for Taskbar {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        serial: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.serial = serial;
        let target = self.target(surface);
        self.icons.has_keyboard = matches!(target, Some(Target::Icons(_)));
        if let Some(Target::Icons(index)) = target {
            self.icons.in_use = index;
        }
        if matches!(target, Some(Target::Shot(_))) {
            self.screenshot_has_keyboard();
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        self.icons.has_keyboard = false;
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.serial = serial;
        self.key(&event);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(&event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.control = modifiers.ctrl;
        self.shift = modifiers.shift;
    }
}

impl KeyboardLayoutHandler for Taskbar {
    fn group(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &ZcosmicKeyboardLayoutV1,
        group: u32,
    ) {
        if self.layout != group {
            self.layout = group;
            self.redraw_all();
        }
    }
}

impl PopupHandler for Taskbar {
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &PopupSurface,
        configure: PopupConfigure,
    ) {
        for popup in [&mut self.popup, &mut self.flyout].into_iter().flatten() {
            if popup.surface == *surface {
                popup.view.size = (configure.width as f32, configure.height as f32);
                popup.view.needs_draw = true;
            }
        }
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &PopupSurface) {
        if (self.flyout.as_ref()).is_some_and(|flyout| flyout.surface == *surface) {
            self.close_flyout();
        }
        if (self.popup.as_ref()).is_some_and(|popup| popup.surface == *surface) {
            self.close_popup();
        }
    }
}

/// The library wants this, but the taskbar has no normal windows.
impl WindowHandler for Taskbar {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {}

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        _: WindowConfigure,
        _: u32,
    ) {
    }
}

impl ToplevelInfoHandler for Taskbar {
    fn toplevel_info_state(&mut self) -> &mut ToplevelInfoState {
        &mut self.windows
    }

    fn new_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WindowId) {
        self.windows_changed = true;
    }

    fn update_toplevel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WindowId) {
        self.windows_changed = true;
    }

    fn toplevel_closed(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &WindowId) {
        self.windows_changed = true;
        self.last_used.remove(window);
        if let Some(handle) = self.handle(window) {
            handle.destroy();
        }
        window.destroy();
    }
}

impl ToplevelManagerHandler for Taskbar {
    fn toplevel_manager_state(&mut self) -> &mut ToplevelManagerState {
        &mut self.window_manager
    }

    fn capabilities(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: Vec<WEnum<ManagerCapability>>,
    ) {
    }
}

impl LayerShellHandler for Taskbar {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, closed: &LayerSurface) {
        self.remove_output(|_, layer| layer == closed);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let (width, height) = configure.new_size;
        if let Some(bar) = self.bars.iter_mut().find(|bar| bar.layer == *layer) {
            bar.view.size = (width as f32, height as f32);
            bar.view.needs_draw = true;
        }
        if let Some(window) = self.notice_window.as_mut()
            && window.layer == *layer
        {
            window.view.size = (width as f32, height as f32);
            window.view.needs_draw = true;
        }
        if let Some(window) = self.overview.window.as_mut()
            && window.layer == *layer
        {
            window.view.size = (width as f32, height as f32);
            window.view.needs_draw = true;
        }
        for window in (self.icons.windows.iter_mut()).filter(|window| window.layer == *layer) {
            window.view.size = (width as f32, height as f32);
            window.view.needs_draw = true;
        }
        let widgets = self
            .widgets
            .windows
            .iter_mut()
            .map(|it| (&it.layer, &mut it.view));
        let osd = self
            .osd
            .window
            .iter_mut()
            .map(|it| (&it.layer, &mut it.view));
        let shots = self
            .shots
            .windows
            .iter_mut()
            .map(|it| (&it.layer, &mut it.view));
        for (_, view) in widgets
            .chain(osd)
            .chain(shots)
            .filter(|(other, _)| *other == layer)
        {
            view.size = (width as f32, height as f32);
            view.needs_draw = true;
        }
        let wallpaper = (self.wallpapers.iter_mut()).find(|wallpaper| wallpaper.layer == *layer);
        if let Some(wallpaper) = wallpaper {
            wallpaper.size = (width, height);
            self.update_wallpapers();
        }
    }
}

impl OutputHandler for Taskbar {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        self.add_screen(output);
    }

    /// It has another place among the others, or another size.
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.redraw_all();
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, gone: WlOutput) {
        self.remove_output(|output, _| *output == gone);
    }
}

impl CompositorHandler for Taskbar {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        scale: i32,
    ) {
        let scale = scale.max(1);
        let wallpaper =
            (self.wallpapers.iter_mut()).find(|wallpaper| wallpaper.layer.wl_surface() == surface);
        if let Some(wallpaper) = wallpaper {
            wallpaper.scale = scale as u32;
            self.update_wallpapers();
        } else if let Some(target) = self.target(surface)
            && let Some(view) = self.any_view(target)
        {
            view.scale = scale as f32;
            view.needs_draw = true;
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    /// The screen is ready for another picture. `Taskbar::refresh` runs next.
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if let Some(target) = self.target(surface)
            && let Some(view) = self.any_view(target)
        {
            view.waiting = false;
            return;
        }
        let wallpaper =
            (self.wallpapers.iter_mut()).find(|wallpaper| wallpaper.layer.wl_surface() == surface);
        if let Some(moving) = wallpaper.and_then(|it| it.moving.as_mut()) {
            moving.waiting = false;
            self.show_moving(surface);
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl SeatHandler for Taskbar {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        self.clipboard.add_seat(qh, &seat);
        self.copied.add_seat(qh, &seat);
        match capability {
            Capability::Pointer if self.mouse.is_none() => {
                let Ok(pointer) = self.seats.get_pointer(qh, &seat) else {
                    return;
                };
                let shapes = self.cursor_shapes.as_ref();
                let cursor = shapes.map(|shapes| shapes.get_shape_device(&pointer, qh));
                self.mouse = Some(Mouse { cursor, pointer });
            }
            Capability::Touch if self.touch.device.is_none() => {
                self.touch.device = self.seats.get_touch(qh, &seat).ok();
            }
            Capability::Keyboard if self.keyboard.is_none() => {
                let repeat = Box::new(|taskbar: &mut Taskbar, _: &WlKeyboard, event| {
                    taskbar.key(&event);
                });
                let events = self.events.clone();
                let keyboard = self
                    .seats
                    .get_keyboard_with_repeat(qh, &seat, None, events, repeat);
                let Ok(keyboard) = keyboard else {
                    return;
                };
                self.keyboard = Some(Keyboard {
                    layout: self.layout_state.get_keyboard_layout(&keyboard, qh),
                    keyboard,
                });
            }
            _ => return,
        }
        self.seat = Some(seat);
        self.update_idle();
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if self.seat.as_ref() != Some(&seat) {
            return;
        }
        match capability {
            Capability::Pointer => {
                if let Some(mouse) = self.mouse.take() {
                    if let Some(cursor) = mouse.cursor {
                        cursor.destroy();
                    }
                    mouse.pointer.release();
                }
                for bar in &mut self.bars {
                    bar.view.needs_draw |= bar.view.memory.move_mouse(None);
                }
            }
            Capability::Touch => {
                touch::cancel(self);
                if let Some(device) = self.touch.device.take() {
                    device.release();
                }
            }
            Capability::Keyboard => {
                if let Some(keyboard) = self.keyboard.take() {
                    if let Some(layout) = keyboard.layout {
                        layout.destroy();
                    }
                    keyboard.keyboard.release();
                }
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, conn: &Connection, qh: &QueueHandle<Self>, seat: WlSeat) {
        self.remove_capability(conn, qh, seat.clone(), Capability::Pointer);
        self.remove_capability(conn, qh, seat.clone(), Capability::Keyboard);
        if self.seat.as_ref() == Some(&seat) {
            self.seat = None;
        }
    }
}

impl ShmHandler for Taskbar {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Taskbar {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(Taskbar);
delegate_output!(Taskbar);
delegate_shm!(Taskbar);
delegate_seat!(Taskbar);
delegate_pointer!(Taskbar);
delegate_keyboard!(Taskbar);
handle_touch!(Taskbar);
delegate_layer!(Taskbar);
delegate_xdg_shell!(Taskbar);
delegate_xdg_popup!(Taskbar);
delegate_registry!(Taskbar);
cosmic_client_toolkit::delegate_toplevel_info!(Taskbar);
cosmic_client_toolkit::delegate_toplevel_manager!(Taskbar);
cosmic_client_toolkit::delegate_keyboard_layout!(Taskbar);
