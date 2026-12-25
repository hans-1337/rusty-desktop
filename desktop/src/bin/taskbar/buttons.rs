// SPDX-License-Identifier: GPL-3.0-only

//! Which app buttons the taskbar has, and what a click does.

/// An open window.
#[derive(Clone, Debug, PartialEq)]
pub struct Window<Id> {
    pub id: Id,
    /// The `id` of its app.
    pub app: String,
    pub title: String,
    /// The window in use.
    pub active: bool,
    /// Higher for windows that were used later.
    pub last_used: u64,
}

/// One app: pinned, running, or both.
#[derive(Clone, Debug, PartialEq)]
pub struct Button<Id> {
    pub app: String,
    /// In the order they were opened.
    pub windows: Vec<Window<Id>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Click<Id> {
    Start,
    Show(Id),
    Minimize(Id),
}

impl<Id: Clone> Button<Id> {
    pub fn is_active(&self) -> bool {
        self.windows.iter().any(|window| window.active)
    }

    /// Like on Windows: start the app, show its window, or minimize it if it is
    /// in use already. With several windows, each click shows the next one.
    pub fn click(&self) -> Click<Id> {
        let count = self.windows.len();
        match self.windows.iter().position(|window| window.active) {
            Some(0) if count == 1 => Click::Minimize(self.windows[0].id.clone()),
            Some(active) => Click::Show(self.windows[(active + 1) % count].id.clone()),
            None => match self.windows.iter().max_by_key(|window| window.last_used) {
                Some(window) => Click::Show(window.id.clone()),
                None => Click::Start,
            },
        }
    }
}

/// Pinned apps come first, then the other running ones.
pub fn buttons<Id>(pinned: &[String], windows: Vec<Window<Id>>) -> Vec<Button<Id>> {
    let mut buttons: Vec<Button<Id>> = pinned
        .iter()
        .map(|app| Button {
            app: app.clone(),
            windows: Vec::new(),
        })
        .collect();
    for window in windows {
        match buttons.iter_mut().find(|button| button.app == window.app) {
            Some(button) => button.windows.push(window),
            None => buttons.push(Button {
                app: window.app.clone(),
                windows: vec![window],
            }),
        }
    }
    buttons
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u32, app: &str, active: bool, last_used: u64) -> Window<u32> {
        Window {
            id,
            app: app.into(),
            title: String::new(),
            active,
            last_used,
        }
    }

    fn click(windows: Vec<Window<u32>>) -> Click<u32> {
        buttons(&["a".into()], windows)[0].click()
    }

    #[test]
    fn clicks() {
        assert_eq!(click(vec![]), Click::Start);
        assert_eq!(click(vec![window(1, "a", false, 0)]), Click::Show(1));
        assert_eq!(click(vec![window(1, "a", true, 0)]), Click::Minimize(1));
    }

    #[test]
    fn several_windows_take_turns() {
        let windows = |active: u32| (1..=3).map(|id| window(id, "a", id == active, 0)).collect();
        assert_eq!(click(windows(1)), Click::Show(2));
        assert_eq!(click(windows(3)), Click::Show(1));
        // None in use: the one that was used last.
        let windows = vec![window(1, "a", false, 7), window(2, "a", false, 3)];
        assert_eq!(click(windows), Click::Show(1));
    }

    #[test]
    fn pinned_apps_come_first() {
        let windows = vec![
            window(1, "x", false, 0),
            window(2, "b", false, 0),
            window(3, "x", true, 0),
        ];
        let buttons = buttons(&["a".into(), "b".into()], windows);
        let apps: Vec<_> = buttons
            .iter()
            .map(|button| {
                (
                    button.app.as_str(),
                    button.windows.len(),
                    button.is_active(),
                )
            })
            .collect();
        assert_eq!(apps, [("a", 0, false), ("b", 1, false), ("x", 2, true)]);
    }
}
