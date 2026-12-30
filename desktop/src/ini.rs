// SPDX-License-Identifier: GPL-3.0-only

//! Changes single lines of files like ".desktop" or "mimeapps.list", and leaves
//! everything else as it is.

/// The lines of a section, without its title.
fn section<'a>(text: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let title = format!("[{name}]");
    text.lines()
        .skip_while(move |line| line.trim() != title)
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
}

pub fn get<'a>(text: &'a str, name: &str, key: &str) -> Option<&'a str> {
    section(text, name)
        .filter_map(|line| line.split_once('='))
        .find(|(other, _)| other.trim() == key)
        .map(|(_, value)| value.trim())
}

/// `None` removes the line. The value is one line, whatever is in it.
pub fn set(text: &str, name: &str, key: &str, value: Option<&str>) -> String {
    let title = format!("[{name}]");
    let new = value.map(|value| format!("{key}={}", value.replace(['\n', '\r'], " ")));
    let is_key = |line: &str| (line.split_once('=')).is_some_and(|(other, _)| other.trim() == key);
    let mut lines: Vec<String> = Vec::new();
    let (mut inside, mut found) = (false, false);
    for line in text.lines() {
        if line.trim_start().starts_with('[') {
            inside = line.trim() == title;
        }
        if inside && is_key(line) {
            continue;
        }
        lines.push(line.into());
        // Right below the title, so it doesn't matter where the section ends.
        if inside && !found && line.trim() == title {
            found = true;
            lines.extend(new.clone());
        }
    }
    if !found && let Some(new) = new {
        lines.extend([title, new]);
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_line_changes() {
        let old = "# mine\n[A]\nx=1\ny = 2\n\n[B]\nx=3\n";
        assert_eq!(get(old, "A", "y"), Some("2"));
        assert_eq!(get(old, "B", "y"), None);
        let new = set(old, "A", "x", Some("9"));
        assert_eq!(new, "# mine\n[A]\nx=9\ny = 2\n\n[B]\nx=3\n");
        assert_eq!(set(old, "B", "x", None), "# mine\n[A]\nx=1\ny = 2\n\n[B]\n");
        assert_eq!(set("", "A", "x", Some("1")), "[A]\nx=1\n");
        assert_eq!(set(old, "C", "z", None), old);
    }

    #[test]
    fn a_value_stays_on_its_line() {
        let new = set("[A]\n", "A", "Name", Some("a\nExec=evil"));
        assert_eq!(get(&new, "A", "Exec"), None);
    }
}
