// SPDX-License-Identifier: GPL-3.0-only

//! Tells the window manager about the settings that concern it: dark mode, the
//! accent color, keyboard, mouse and touchpad. It reads them from its own files.

use crate::{
    config::{Animations, Config, Mouse, Touchpad, config_home, write},
    theme::{Theme, parse},
};

pub fn apply(config: &Config) {
    let folder = config_home().join("cosmic");
    let save = |path: &str, text: String| {
        if let Err(err) = write(&folder.join(path), &text) {
            eprintln!("Couldn't write {path}: {err}");
        }
    };
    // The frame around the window in use.
    if let Some([red, green, blue, _]) = parse(&config.look.accent) {
        let part = |value: u8| value as f32 / 255.0;
        let color = format!(
            "Some((red: {:?}, green: {:?}, blue: {:?}))",
            part(red),
            part(green),
            part(blue)
        );
        for theme in ["Dark", "Light"] {
            let path = format!("com.system76.CosmicTheme.{theme}/v2/window_hint");
            save(&path, color.clone());
        }
    }
    let dark = Theme::new(config).dark;
    save("com.system76.CosmicTheme.Mode/v1/is_dark", dark.to_string());
    let comp = |name: &str, text: String| save(&format!("com.system76.CosmicComp/v1/{name}"), text);
    comp("xkb_config", keyboard(config));
    let num_lock = match config.keyboard.num_lock {
        true => "BootOn",
        false => "BootOff",
    };
    comp("keyboard_config", format!("(numlock_state: {num_lock})"));
    comp("input_default", mouse(&config.mouse));
    comp("input_touchpad", touchpad(&config.touchpad));
    let size = config.mouse.pointer_size.clamp(16, 96);
    comp("cursor_size", format!("Some({size})"));
    let shake = config.mouse.shake_to_find.to_string();
    comp("cursor_shake_to_find", shake);
    comp("animations", animations(&config.animations));
}

fn animations(animations: &Animations) -> String {
    format!(
        "(enabled: {}, speed: {}, windows: {:?}, menus: {:?}, lock: {:?}, minimize: {}, \
         move_windows: {})",
        animations.on,
        animations.speed.clamp(20, 500),
        animations.windows,
        animations.menus,
        animations.lock,
        animations.minimize,
        animations.move_windows,
    )
}

fn speed(speed: f32, acceleration: bool) -> String {
    let profile = if acceleration { "Adaptive" } else { "Flat" };
    let speed = speed.clamp(-1.0, 1.0);
    format!("Some((profile: Some({profile}), speed: {speed:?}))")
}

fn scrolling(natural: bool, speed: f32) -> String {
    let speed = speed.clamp(0.1, 10.0);
    format!(
        "Some((method: None, natural_scroll: Some({natural}), scroll_button: None, \
         scroll_factor: Some({speed:?})))"
    )
}

fn mouse(mouse: &Mouse) -> String {
    format!(
        "(state: Enabled, acceleration: {}, left_handed: Some({}), scroll_config: {})",
        speed(mouse.speed, mouse.acceleration),
        mouse.left_handed,
        scrolling(mouse.natural_scroll, mouse.scroll_speed),
    )
}

fn touchpad(touchpad: &Touchpad) -> String {
    let state = match (touchpad.enabled, touchpad.off_with_mouse) {
        (false, _) => "Disabled",
        (true, true) => "DisabledOnExternalMouse",
        (true, false) => "Enabled",
    };
    let click = match touchpad.two_finger_click {
        true => "Clickfinger",
        false => "ButtonAreas",
    };
    format!(
        "(state: {state}, acceleration: {}, click_method: Some({click}), \
         disable_while_typing: Some({}), scroll_config: {}, tap_config: Some((enabled: {}, \
         button_map: Some(LeftRightMiddle), drag: true, drag_lock: false)))",
        speed(touchpad.speed, touchpad.acceleration),
        touchpad.off_while_typing,
        scrolling(touchpad.natural_scroll, touchpad.scroll_speed),
        touchpad.tap,
    )
}

fn keyboard(config: &Config) -> String {
    let layouts = config.keyboard.layouts.iter();
    let (names, variants): (Vec<_>, Vec<_>) = layouts.map(|layout| split(layout)).unzip();
    let options = match config.keyboard.options.is_empty() {
        true => "None".into(),
        false => format!("Some({:?})", config.keyboard.options),
    };
    format!(
        "(rules: \"\", model: \"\", layout: {:?}, variant: {:?}, options: {options}, \
         repeat_delay: {}, repeat_rate: {})",
        names.join(","),
        variants.join(","),
        config.keyboard.repeat_delay.clamp(100, 2000),
        config.keyboard.repeat_rate.clamp(1, 100),
    )
}

/// "cz(qwerty)" is the layout "cz" in the variant "qwerty".
pub fn split(layout: &str) -> (&str, &str) {
    match layout.split_once('(') {
        Some((name, variant)) => (name, variant.trim_end_matches(')')),
        None => (layout, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboards() {
        let mut config = Config::default();
        config.keyboard.layouts = vec!["cz(qwerty)".into(), "us".into()];
        config.keyboard.options = "grp:shifts_toggle".into();
        assert_eq!(
            keyboard(&config),
            r#"(rules: "", model: "", layout: "cz,us", variant: "qwerty,", options: Some("grp:shifts_toggle"), repeat_delay: 600, repeat_rate: 25)"#
        );
    }
}
