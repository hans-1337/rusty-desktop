// SPDX-License-Identifier: GPL-3.0-only

//! Keyboard shortcuts of the user. The window manager reads them from its own
//! file, on top of the ones in `data/keybindings.ron`.

use crate::config::Shortcut;

/// The names that the window manager has for keys like "Ctrl".
const MODIFIERS: [(&str, &str); 4] = [
    ("Ctrl", "Ctrl"),
    ("Alt", "Alt"),
    ("Super", "Super"),
    ("Shift", "Shift"),
];

/// Splits "Ctrl+Shift+T" into the keys that are held, and the one that is
/// pressed. `None` if it isn't a shortcut.
fn split(keys: &str) -> Option<(Vec<&'static str>, &str)> {
    let mut held = Vec::new();
    let mut rest = keys.trim();
    while let Some((first, after)) = rest.split_once('+') {
        let Some((_, name)) = MODIFIERS.iter().find(|(name, _)| *name == first) else {
            break;
        };
        held.push(*name);
        rest = after;
    }
    // Only names of keys, so that nothing else gets into the file.
    let fine = |char: char| char.is_ascii_alphanumeric() || char == '_';
    (!rest.is_empty() && rest.chars().all(fine)).then_some((held, rest))
}

/// A single letter would make it impossible to type that letter.
pub fn is_safe(keys: &str) -> bool {
    split(keys).is_some_and(|(held, key)| {
        let special = key.len() > 1 && (key.starts_with('F') || key.starts_with("XF86"));
        let types = !["Return", "space", "BackSpace", "Tab", "Delete"].contains(&key);
        special
            || held.iter().any(|name| *name != "Shift") && (types || held.len() > 1)
            || held.contains(&"Super")
    })
}

/// How people write it: "Win" is what is printed on most keyboards.
pub fn pretty(keys: &str) -> String {
    keys.replace("Super+", "Win+").replace('+', " + ")
}

/// The first line of the file, so that a file of somebody else isn't replaced.
const MARK: &str = "// Written by the Settings app, changes here get lost.";

pub fn is_ours(file: &str) -> bool {
    file.starts_with(MARK)
}

pub fn file(shortcuts: &[Shortcut]) -> String {
    let mut text = format!("{MARK}\n{{\n");
    for shortcut in shortcuts {
        let command = shortcut.command.trim();
        let Some((held, key)) = split(&shortcut.keys).filter(|_| !command.is_empty()) else {
            continue;
        };
        if !is_safe(&shortcut.keys) {
            continue;
        }
        // Letters are lowercase there, Shift is a key of its own.
        let key = match key.len() {
            1 => key.to_lowercase(),
            _ => key.into(),
        };
        text += &format!(
            "    (modifiers: [{}], key: {key:?}): Spawn({command:?}),\n",
            held.join(", ")
        );
    }
    text + "}\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_window_manager_gets() {
        let shortcut = |keys: &str, command: &str| Shortcut {
            keys: keys.into(),
            command: command.into(),
        };
        let text = file(&[
            shortcut("Super+Shift+B", "firefox \"a b\""),
            shortcut("F9", "htop"),
            shortcut("A", "would-block-typing"),
            shortcut("Super+x): Terminate, (key", "evil"),
            shortcut("Ctrl+Alt+K", " "),
        ]);
        let expected = "{\n    (modifiers: [Super, Shift], key: \"b\"): \
                        Spawn(\"firefox \\\"a b\\\"\"),\n    (modifiers: [], key: \"F9\"): \
                        Spawn(\"htop\"),\n}\n";
        assert!(is_ours(&text) && !is_ours("{}"));
        assert_eq!(text.split_once('\n').unwrap().1, expected);
    }

    #[test]
    fn typing_still_works() {
        assert!(is_safe("Super+E") && is_safe("Ctrl+Alt+T") && is_safe("F5"));
        assert!(!is_safe("Shift+A") && !is_safe("Return") && !is_safe(""));
        assert_eq!(pretty("Super+Shift+B"), "Win + Shift + B");
    }
}
