// SPDX-License-Identifier: GPL-3.0-only

//! Windows, menus and the lock screen while they disappear. The program that
//! they belonged to doesn't show them anymore, so a picture of them is kept.

use std::time::{Duration, Instant};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::{
                Kind as ElementKind, RenderElement,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                utils::RescaleRenderElement,
            },
            gles::GlesRenderbuffer,
            utils::with_renderer_surface_state,
        },
    },
    desktop::{
        WindowSurfaceType, layer_map_for_output, space::SpaceElement, utils::bbox_from_surface_tree,
    },
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::{
        compositor::{get_role, with_states},
        shell::xdg::{
            PopupCachedState, SurfaceCachedState, XDG_POPUP_ROLE, XDG_TOPLEVEL_ROLE,
            XdgPopupSurfaceData,
        },
    },
};
use tracing::warn;

use super::{
    CosmicMapped,
    animation::{self, AnimationStyle, Kind, Step},
};
use crate::{
    backend::render::{
        RendererRef,
        element::AsGlowRenderer,
        wayland::{SurfaceRenderElement, push_render_elements_from_surface_tree},
    },
    shell::element::CosmicMappedRenderElement,
    state::State,
    utils::prelude::*,
    wayland::protocols::workspace::WorkspaceHandle,
};

/// Around a window, for its shadow.
const MARGIN: i32 = 48;

#[derive(Debug)]
pub struct Closing {
    kind: Kind,
    pub output: Output,
    /// Windows disappear with their desktop, everything else is above that.
    pub workspace: Option<WorkspaceHandle>,
    picture: MemoryRenderBuffer,
    /// All of it.
    pixels: Rectangle<f64, Logical>,
    /// Where the picture belongs on the output.
    place: Rectangle<i32, Logical>,
    /// The direction in which it slides, and the point that it shrinks to.
    towards: Point<f64, Logical>,
    start: Instant,
}

pub type ClosingElement<R> = RescaleRenderElement<MemoryRenderBufferRenderElement<R>>;

impl Closing {
    /// A bit after the last step, so that the empty place was drawn too.
    pub fn is_over(&self) -> bool {
        self.start.elapsed() >= self.kind.duration() + Duration::from_millis(50)
    }

    pub fn element<R>(&self, renderer: &mut R) -> Option<ClosingElement<R>>
    where
        R: AsGlowRenderer,
        R::TextureId: Send + Clone + 'static,
    {
        let since = self.start.elapsed();
        if since >= self.kind.duration() {
            return None;
        }
        let step = self.kind.closing(since);
        let scale = self.output.current_scale().fractional_scale();
        let place = self.place.to_f64();
        let shift = slide(self.kind, step, self.towards, place.size);
        let origin = shrink_to(place, self.towards) + shift;
        let element = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            (place.loc + shift).to_physical(scale),
            &self.picture,
            Some(step.alpha),
            // It has as many pixels as the screen, not as many as in the layout.
            Some(self.pixels),
            Some(self.place.size),
            ElementKind::Unspecified,
        );
        match element {
            Ok(element) => Some(RescaleRenderElement::from_element(
                element,
                origin.to_physical(scale).to_i32_round(),
                step.scale,
            )),
            Err(err) => {
                warn!("Couldn't draw something that closes: {err}");
                None
            }
        }
    }
}

/// How far away something is at this moment.
pub fn slide(
    kind: Kind,
    step: Step,
    towards: Point<f64, Logical>,
    size: Size<f64, Logical>,
) -> Point<f64, Logical> {
    let distance = match kind {
        Kind::Lock => size.h,
        _ => animation::SLIDE,
    };
    towards.upscale(step.shift * distance)
}

/// The point that stays where it is while the size changes: the middle, or for
/// menus the edge where they come from.
pub fn shrink_to(
    place: Rectangle<f64, Logical>,
    towards: Point<f64, Logical>,
) -> Point<f64, Logical> {
    let along = |start: f64, size: f64, direction: f64| start + size * (0.5 + direction * 0.5);
    Point::from((
        along(place.loc.x, place.size.w, towards.x),
        along(place.loc.y, place.size.h, towards.y),
    ))
}

/// Where a menu comes from: out of the bar, or from above if it was opened on
/// the wallpaper.
pub fn menu_direction(
    menu: Rectangle<i32, Logical>,
    parent: Rectangle<i32, Logical>,
) -> Point<f64, Logical> {
    let direction = if menu.loc.y + menu.size.h <= parent.loc.y {
        (0.0, 1.0)
    } else if menu.loc.x + menu.size.w <= parent.loc.x {
        (1.0, 0.0)
    } else if menu.loc.x >= parent.loc.x + parent.size.w {
        (-1.0, 0.0)
    } else {
        (0.0, -1.0)
    };
    direction.into()
}

const DOWN: Point<f64, Logical> = Point::new(0.0, 1.0);
pub const UP: Point<f64, Logical> = Point::new(0.0, -1.0);

pub fn has_picture(surface: &WlSurface) -> bool {
    with_renderer_surface_state(surface, |state| state.buffer().is_some()).unwrap_or(false)
}

/// The surface that a menu belongs to, and where its upper left corner is from
/// there. A menu can be opened from another one.
fn popup_root(surface: &WlSurface) -> Option<(WlSurface, Point<i32, Logical>)> {
    let (mut root, mut offset) = with_states(surface, |states| {
        let mut cached = states.cached_state.get::<SurfaceCachedState>();
        let geometry = cached.current().geometry.unwrap_or_default();
        (surface.clone(), Point::default() - geometry.loc)
    });
    while get_role(&root) == Some(XDG_POPUP_ROLE) {
        let (parent, place) = with_states(&root, |states| {
            let mut cached = states.cached_state.get::<PopupCachedState>();
            let acked = cached.current().last_acked;
            let place = acked.map(|configure| configure.state.geometry.loc);
            let data = states.data_map.get::<XdgPopupSurfaceData>();
            let parent = data.and_then(|data| data.lock().unwrap().parent.clone());
            (parent, place.unwrap_or_default())
        });
        offset += place;
        root = parent?;
    }
    Some((root, offset))
}

/// Draws the elements without the rest of the screen. They have to be placed
/// so that the picture starts at (0, 0).
fn take_picture<R, E>(
    renderer: &mut R,
    elements: &[E],
    size: Size<i32, Physical>,
) -> anyhow::Result<MemoryRenderBuffer>
where
    R: AsGlowRenderer + Offscreen<GlesRenderbuffer> + ExportMem,
    R::TextureId: Send + Clone + 'static,
    R::Error: Send + Sync + 'static,
    E: RenderElement<R>,
{
    let format = Fourcc::Abgr8888;
    let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);
    let mut target = Offscreen::<GlesRenderbuffer>::create_buffer(renderer, format, buffer_size)?;
    let mut target = renderer.bind(&mut target)?;
    let mut tracker = OutputDamageTracker::new(size, 1.0, Transform::Normal);
    tracker
        .render_output(renderer, &mut target, 0, elements, [0.0; 4])
        .map_err(|err| anyhow::anyhow!("{err}"))?;
    let area = Rectangle::from_size(buffer_size);
    let mapping = renderer.copy_framebuffer(&target, area, format)?;
    let pixels = renderer.map_texture(&mapping)?;
    Ok(MemoryRenderBuffer::from_slice(
        pixels,
        format,
        buffer_size,
        1,
        Transform::Normal,
        None,
    ))
}

fn surface_picture<R>(
    renderer: &mut R,
    surface: &WlSurface,
    corner: Point<i32, Logical>,
    size: Size<i32, Physical>,
    scale: f64,
) -> anyhow::Result<MemoryRenderBuffer>
where
    R: AsGlowRenderer,
    R::TextureId: Send + Clone + 'static,
    R::Error: Send + Sync + 'static,
{
    let mut elements: Vec<SurfaceRenderElement<R>> = Vec::new();
    let place = bbox_from_surface_tree(surface, (0, 0)).to_f64();
    push_render_elements_from_surface_tree(
        renderer,
        surface,
        Point::<i32, Logical>::from((-corner.x, -corner.y))
            .to_f64()
            .to_physical(scale)
            .to_i32_round(),
        place,
        Scale::from(scale),
        1.0,
        false,
        [0; 4],
        None,
        0,
        ElementKind::Unspecified,
        &mut |element| elements.push(element),
        None,
    );
    take_picture(renderer, &elements, size)
}

/// What is needed to draw one.
enum Subject {
    Window(CosmicMapped),
    Surface(WlSurface),
}

impl State {
    /// Has to be called while a window or a menu can still be drawn, so before
    /// its surface is gone. It doesn't matter if that happens more than once:
    /// only the first time still has something to show.
    pub fn animate_closing(&mut self, surface: &WlSurface) {
        match get_role(surface) {
            Some(XDG_TOPLEVEL_ROLE) => self.animate_closing_window(surface),
            Some(XDG_POPUP_ROLE) => self.animate_closing_menu(surface),
            _ => {}
        }
    }

    pub fn animate_closing_window(&mut self, surface: &WlSurface) {
        if Kind::Window.style() == AnimationStyle::None || !has_picture(surface) {
            return;
        }
        let shell = self.common.shell.read();
        if shell.session_lock.is_some() {
            return;
        }
        let found = shell.element_for_surface(surface).and_then(|window| {
            // One tab of several: the window stays.
            if window.windows().count() != 1 {
                return None;
            }
            shell.outputs().find_map(|output| {
                let workspace = shell.active_space(output)?;
                let place = workspace.floating_layer.element_geometry(window)?;
                Some((window.clone(), output.clone(), workspace.handle, place))
            })
        });
        std::mem::drop(shell);
        let Some((window, output, workspace, place)) = found else {
            return;
        };
        let mut place = place.as_logical();
        place.loc -= (MARGIN, MARGIN).into();
        place.size += (2 * MARGIN, 2 * MARGIN).into();
        let subject = Subject::Window(window);
        self.keep_picture(Kind::Window, subject, output, Some(workspace), place, DOWN);
    }

    fn animate_closing_menu(&mut self, surface: &WlSurface) {
        if Kind::Menu.style() == AnimationStyle::None || !has_picture(surface) {
            return;
        }
        let shell = self.common.shell.read();
        if shell.session_lock.is_some() {
            return;
        }
        // The popup itself may be gone already, but its surface still knows this.
        let found = popup_root(surface).and_then(|(root, offset)| {
            shell.outputs().find_map(|output| {
                let map = layer_map_for_output(output);
                let layer = map.layer_for_surface(&root, WindowSurfaceType::TOPLEVEL)?;
                let parent = map.layer_geometry(layer)?;
                Some((output.clone(), parent, parent.loc + offset))
            })
        });
        std::mem::drop(shell);
        let Some((output, parent, corner)) = found else {
            return;
        };
        let mut place = bbox_from_surface_tree(surface, (0, 0));
        place.loc += corner;
        let towards = menu_direction(place, parent);
        let subject = Subject::Surface(surface.clone());
        self.keep_picture(Kind::Menu, subject, output, None, place, towards);
    }

    /// Before the lock screen goes away.
    pub fn animate_unlocking(&mut self) {
        if Kind::Lock.style() == AnimationStyle::None {
            return;
        }
        let shell = self.common.shell.read();
        let Some(lock) = &shell.session_lock else {
            return;
        };
        let surfaces: Vec<_> = (lock.surfaces.iter())
            .map(|(output, surface)| (output.clone(), surface.wl_surface().clone()))
            .filter(|(_, surface)| has_picture(surface))
            .collect();
        std::mem::drop(shell);
        for (output, surface) in surfaces {
            let place = Rectangle::from_size(output.geometry().size.as_logical());
            let subject = Subject::Surface(surface);
            self.keep_picture(Kind::Lock, subject, output, None, place, UP);
        }
    }

    fn keep_picture(
        &mut self,
        kind: Kind,
        subject: Subject,
        output: Output,
        workspace: Option<WorkspaceHandle>,
        place: Rectangle<i32, Logical>,
        towards: Point<f64, Logical>,
    ) {
        let scale = output.current_scale().fractional_scale();
        let size: Size<i32, Physical> = place.size.to_f64().to_physical(scale).to_i32_round();
        if size.w < 1 || size.h < 1 || size.w > 8192 || size.h > 8192 {
            return;
        }

        fn draw<R>(
            renderer: &mut R,
            subject: &Subject,
            size: Size<i32, Physical>,
            scale: f64,
        ) -> anyhow::Result<MemoryRenderBuffer>
        where
            R: AsGlowRenderer,
            R::TextureId: Send + Clone + 'static,
            R::Error: Send + Sync + 'static,
            CosmicMappedRenderElement<R>: RenderElement<R>,
        {
            match subject {
                Subject::Surface(surface) => {
                    let corner = bbox_from_surface_tree(surface, (0, 0)).loc;
                    surface_picture(renderer, surface, corner, size, scale)
                }
                Subject::Window(window) => {
                    let mut elements: Vec<CosmicMappedRenderElement<R>> = Vec::new();
                    let mut lower = Vec::new();
                    let corner = Point::<i32, Logical>::from((MARGIN, MARGIN));
                    let location = (corner - window.geometry().loc)
                        .to_f64()
                        .to_physical(scale)
                        .to_i32_round();
                    window.push_render_elements(
                        renderer,
                        location,
                        None,
                        scale.into(),
                        1.0,
                        None,
                        None,
                        &mut |element| elements.push(element),
                        &mut |element| lower.push(element),
                    );
                    let shadow = window.shadow_render_element(
                        renderer,
                        location,
                        None,
                        scale.into(),
                        1.0,
                        1.0,
                    );
                    elements.extend(shadow);
                    elements.extend(lower);
                    take_picture(renderer, &elements, size)
                }
            }
        }

        let renderer = self
            .backend
            .offscreen_renderer(|kms| *kms.primary_node.read().unwrap());
        let picture = match renderer {
            Ok(RendererRef::Glow(renderer)) => draw(renderer, &subject, size, scale),
            Ok(RendererRef::GlMulti(mut renderer)) => draw(&mut renderer, &subject, size, scale),
            Err(err) => Err(err.into()),
        };
        match picture {
            Ok(picture) => {
                let mut shell = self.common.shell.write();
                shell.closing.push(Closing {
                    kind,
                    output: output.clone(),
                    workspace,
                    picture,
                    pixels: Rectangle::from_size((size.w as f64, size.h as f64).into()),
                    place,
                    towards,
                    start: Instant::now(),
                });
                std::mem::drop(shell);
                self.backend.schedule_render(&output);
            }
            // Then it just disappears.
            Err(err) => warn!("Couldn't keep a picture of something that closes: {err}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus_come_out_of_the_bar() {
        let area = |x, y, w, h| Rectangle::new((x, y).into(), (w, h).into());
        let menu = area(300, 100, 200, 600);
        assert_eq!(menu_direction(menu, area(0, 720, 1280, 48)), DOWN);
        assert_eq!(menu_direction(menu, area(0, 0, 1280, 48)), UP);
        assert_eq!(
            menu_direction(menu, area(0, 0, 60, 768)),
            Point::from((-1.0, 0.0))
        );
        // On the wallpaper.
        assert_eq!(menu_direction(menu, area(0, 0, 1280, 768)), UP);
        let place = area(100, 100, 200, 400).to_f64();
        assert_eq!(shrink_to(place, DOWN), Point::from((200.0, 500.0)));
        assert_eq!(
            shrink_to(place, Point::default()),
            Point::from((200.0, 300.0))
        );
    }
}
