// SPDX-License-Identifier: GPL-3.0-only

//! The Windows 11 style title bar.
//!
//! Want a different look? Change the values in the two "settings" blocks below,
//! or edit the button drawings in `resources/icons/titlebar/`.
//!
//! Only windows that let us draw their title bar use this. Some apps (most GTK
//! apps, for example) draw their own.

use super::window::{CosmicWindowInternal, Message, SSD_HEIGHT};
use cosmic::{
    Apply, Element, Theme,
    iced::{Alignment, Background, Border, Color, Length, core::text},
    theme,
    widget::{self, button, icon},
};

// ---------------------------------------------------------------------------
// Settings: sizes, in pixels. The bar's height is `SSD_HEIGHT` in `window.rs`.
// ---------------------------------------------------------------------------

/// Width of each of the three buttons.
const BUTTON_WIDTH: f32 = 46.0;
/// Size of the drawing inside a button.
const GLYPH_SIZE: u16 = 10;
/// Size of the app's icon on the left.
const APP_ICON_SIZE: u16 = 16;
/// Space left of the app icon, and between the icon and the title.
const TITLE_SPACING: u16 = 8;

// ---------------------------------------------------------------------------
// Settings: colors, as red, green, blue (0-255).
// ---------------------------------------------------------------------------

struct Colors {
    bar: Color,
    text: Color,
    /// Text and buttons of windows you are not currently using.
    text_unfocused: Color,
    button_hovered: Color,
    button_pressed: Color,
}

const DARK: Colors = Colors {
    // The same as `frame` in desktop/src/theme.rs, so the Settings app blends in.
    bar: Color::from_rgb8(11, 11, 13),
    text: Color::from_rgb8(255, 255, 255),
    text_unfocused: Color::from_rgb8(157, 157, 157),
    button_hovered: Color::from_rgb8(32, 32, 36),
    button_pressed: Color::from_rgb8(26, 26, 29),
};

const LIGHT: Colors = Colors {
    bar: Color::from_rgb8(232, 232, 236),
    text: Color::from_rgb8(0, 0, 0),
    text_unfocused: Color::from_rgb8(140, 140, 140),
    button_hovered: Color::from_rgb8(218, 218, 223),
    button_pressed: Color::from_rgb8(208, 208, 214),
};

/// The close button turns red in both themes.
const CLOSE_HOVERED: Color = Color::from_rgb8(196, 43, 28);
const CLOSE_PRESSED: Color = Color::from_rgb8(179, 40, 28);
const CLOSE_GLYPH: Color = Color::from_rgb8(255, 255, 255);

// ---------------------------------------------------------------------------

const MINIMIZE_SVG: &[u8] = include_bytes!("../../../resources/icons/titlebar/minimize.svg");
const MAXIMIZE_SVG: &[u8] = include_bytes!("../../../resources/icons/titlebar/maximize.svg");
const RESTORE_SVG: &[u8] = include_bytes!("../../../resources/icons/titlebar/restore.svg");
const CLOSE_SVG: &[u8] = include_bytes!("../../../resources/icons/titlebar/close.svg");

fn colors(theme: &Theme) -> &'static Colors {
    if theme.cosmic().is_dark {
        &DARK
    } else {
        &LIGHT
    }
}

/// Builds the title bar of one window.
pub(super) fn view(win: &CosmicWindowInternal) -> Element<'static, Message> {
    let focused = win.activated;
    let maximized = win.window.is_maximized(false);

    // Round the bar like the window itself, see `CosmicWindow::corner_radius`.
    let [top_left, top_right] =
        if maximized || (win.is_tiled() && !win.appearance_conf.clip_tiled_windows) {
            [0.0; 2]
        } else {
            let radii = win.theme.cosmic().radius_s();
            [radii[0], radii[1]].map(|x| if x < 4.0 { x } else { x + 4.0 })
        };

    let title = widget::row::with_capacity(2)
        .push(
            icon::from_name(win.window.app_id())
                .size(APP_ICON_SIZE)
                .icon(),
        )
        .push(
            widget::text::caption(win.last_title.clone())
                .wrapping(text::Wrapping::None)
                .ellipsize(text::Ellipsize::End(text::EllipsizeHeightLimit::Lines(1)))
                .width(Length::Fill),
        )
        .spacing(TITLE_SPACING)
        .padding([0, TITLE_SPACING, 0, TITLE_SPACING])
        .align_y(Alignment::Center)
        .width(Length::Fill);

    let maximize_svg = if maximized { RESTORE_SVG } else { MAXIMIZE_SVG };

    widget::row::with_capacity(4)
        .push(title)
        .push(caption_button(
            MINIMIZE_SVG,
            Message::Minimize,
            focused,
            None,
        ))
        .push(caption_button(
            maximize_svg,
            Message::Maximize,
            focused,
            None,
        ))
        .push(caption_button(
            CLOSE_SVG,
            Message::Close,
            focused,
            Some(top_right),
        ))
        .align_y(Alignment::Center)
        .apply(widget::container)
        .width(Length::Fill)
        .height(Length::Fixed(SSD_HEIGHT as f32))
        .class(theme::Container::custom(move |theme| {
            let cosmic = theme.cosmic();
            let colors = colors(theme);
            let mut bar = colors.bar;
            if cosmic.frosted_windows {
                bar.a = cosmic.alpha_map.blurred_alpha(cosmic.frosted);
            }
            let text = if focused {
                colors.text
            } else {
                colors.text_unfocused
            };

            widget::container::Style {
                snap: true,
                icon_color: Some(text),
                text_color: Some(text),
                background: Some(Background::Color(bar)),
                border: Border {
                    radius: [top_left, top_right, 0.0, 0.0].into(),
                    ..Default::default()
                },
                shadow: Default::default(),
            }
        }))
        .apply(widget::mouse_area)
        .on_drag(Message::DragStart)
        .on_double_press(Message::Maximize)
        .on_right_press(Message::Menu)
        .into()
}

/// One of the buttons on the right.
///
/// `close_radius` is only set for the close button: it makes the button red and
/// rounds its corner to match the window.
fn caption_button(
    svg: &'static [u8],
    message: Message,
    window_focused: bool,
    close_radius: Option<f32>,
) -> Element<'static, Message> {
    let is_close = close_radius.is_some();
    let style = move |background: Option<Color>, glyph: Color| button::Style {
        background: background.map(Background::Color),
        border_radius: [0.0, close_radius.unwrap_or(0.0), 0.0, 0.0].into(),
        icon_color: Some(glyph),
        ..button::Style::new()
    };
    let idle = move |theme: &Theme| {
        let colors = colors(theme);
        style(
            None,
            if window_focused {
                colors.text
            } else {
                colors.text_unfocused
            },
        )
    };

    icon::from_svg_bytes(svg)
        .symbolic(true)
        .icon()
        .size(GLYPH_SIZE)
        .apply(widget::container)
        .center_x(Length::Fixed(BUTTON_WIDTH))
        .center_y(Length::Fixed(SSD_HEIGHT as f32))
        .apply(button::custom)
        .padding(0)
        .class(theme::Button::Custom {
            active: Box::new(move |_, theme| idle(theme)),
            disabled: Box::new(idle),
            hovered: Box::new(move |_, theme| {
                if is_close {
                    style(Some(CLOSE_HOVERED), CLOSE_GLYPH)
                } else {
                    let colors = colors(theme);
                    style(Some(colors.button_hovered), colors.text)
                }
            }),
            pressed: Box::new(move |_, theme| {
                if is_close {
                    style(Some(CLOSE_PRESSED), CLOSE_GLYPH)
                } else {
                    let colors = colors(theme);
                    style(Some(colors.button_pressed), colors.text)
                }
            }),
        })
        .on_press(message)
        .into()
}
