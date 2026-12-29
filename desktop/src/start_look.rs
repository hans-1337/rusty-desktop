// SPDX-License-Identifier: GPL-3.0-only

//! How the Start menu looks. A style is a list of parts and a few numbers, so
//! the ready-made ones can do nothing that your own can't do as well.

use serde::{Deserialize, Serialize};

use crate::lang::t;

/// Something in the Start menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Part {
    // The large ones, for the middle.
    Pinned,
    /// Every app, by its name.
    Apps,
    /// Apps and files that were used last.
    Recent,
    /// The lines from `StartLook::places`.
    Places,

    // Everything else is one button.
    Search,
    User,
    Home,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
    Settings,
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
    /// A button that opens a menu with the five above.
    Power,
    /// Pushes everything after it to the other end.
    Space,
}

impl Part {
    pub const BLOCKS: [Part; 4] = [Part::Pinned, Part::Apps, Part::Recent, Part::Places];
    pub const BUTTONS: [Part; 16] = [
        Part::Search,
        Part::User,
        Part::Home,
        Part::Documents,
        Part::Downloads,
        Part::Pictures,
        Part::Music,
        Part::Videos,
        Part::Settings,
        Part::Power,
        Part::Lock,
        Part::Sleep,
        Part::SignOut,
        Part::Restart,
        Part::ShutDown,
        Part::Space,
    ];

    /// For the middle of the menu.
    pub fn is_block(self) -> bool {
        Part::BLOCKS.contains(&self)
    }

    pub fn label(self) -> &'static str {
        match self {
            Part::Pinned => t("Pinned", "Připnuté"),
            Part::Apps => t("All apps", "Všechny aplikace"),
            Part::Recent => t("Recent", "Nedávné"),
            Part::Places => t("Shortcuts", "Zkratky"),
            Part::Search => t("Search", "Hledání"),
            Part::User => t("User", "Uživatel"),
            Part::Home => t("Home folder", "Domovská složka"),
            Part::Documents => t("Documents", "Dokumenty"),
            Part::Downloads => t("Downloads", "Stažené"),
            Part::Pictures => t("Pictures", "Obrázky"),
            Part::Music => t("Music", "Hudba"),
            Part::Videos => t("Videos", "Videa"),
            Part::Settings => t("Settings", "Nastavení"),
            Part::Lock => t("Lock", "Zamknout"),
            Part::Sleep => t("Sleep", "Spánek"),
            Part::SignOut => t("Sign out", "Odhlásit"),
            Part::Restart => t("Restart", "Restartovat"),
            Part::ShutDown => t("Shut down", "Vypnout"),
            Part::Power => t("Power menu", "Nabídka napájení"),
            Part::Space => t("Space", "Mezera"),
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Part::Pinned => "pin",
            Part::Apps => "menu",
            Part::Recent => "clock",
            Part::Places => "folder",
            Part::Search => "search",
            Part::User => "user",
            Part::Home => "home",
            Part::Documents => "file",
            Part::Downloads => "download",
            Part::Pictures => "picture",
            Part::Music => "music",
            Part::Videos => "video",
            Part::Settings => "settings",
            Part::Lock => "lock",
            Part::Sleep => "sleep",
            Part::SignOut => "sign-out",
            Part::Restart => "restart",
            Part::ShutDown | Part::Power => "power",
            Part::Space => "space",
        }
    }
}

/// How the pinned apps are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Grid,
    List,
    Tiles,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TileSize {
    Small,
    #[default]
    Medium,
    Wide,
}

impl TileSize {
    /// In small tiles.
    pub fn cells(self) -> (usize, usize) {
        match self {
            TileSize::Small => (1, 1),
            TileSize::Medium => (2, 2),
            TileSize::Wide => (4, 2),
        }
    }
}

/// Where the menu opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartPlace {
    /// Where its button is.
    #[default]
    Button,
    /// At the left end of the taskbar.
    Left,
    Middle,
    Right,
}

/// Where a part can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StartZone {
    Side,
    Top,
    Middle,
    Bottom,
    Places,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartLook {
    pub place: StartPlace,
    /// A narrow column of icons on the left.
    pub side: Vec<Part>,
    pub top: Vec<Part>,
    pub middle: Vec<Part>,
    pub bottom: Vec<Part>,
    pub places: Vec<Part>,
    /// The parts in the middle are next to each other, not below each other.
    pub beside: bool,
    /// The names of the buttons at the top and bottom, not just icons.
    pub button_names: bool,

    pub layout: Layout,
    pub columns: u32,
    /// Of pinned apps, if other parts are below them.
    pub rows: u32,
    /// Of lists, and of everything if the parts are next to each other.
    pub height: f32,
    pub icon_size: f32,
    /// The names of the pinned apps.
    pub labels: bool,
    /// Tiles in the accent color.
    pub colored_tiles: bool,
    /// Show every app right away instead of the pinned ones.
    pub all_apps: bool,
    /// Letters between the apps in the list of all apps.
    pub letters: bool,
    /// How many recent apps and files there are.
    pub recent: u32,
    pub opacity: f32,
    /// How round it is. Without it, as round as everything else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub corners: Option<f32>,
}

/// One that the user made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartStyle {
    pub name: String,
    #[serde(flatten)]
    pub look: StartLook,
}

impl Default for StartLook {
    fn default() -> Self {
        StartLook::centered()
    }
}

impl StartLook {
    /// The ready-made styles: their name in the settings, what they are called,
    /// and how they look.
    pub fn ready_made() -> [(&'static str, &'static str, StartLook); 3] {
        [
            ("heritage", "Heritage", StartLook::heritage()),
            ("mosaic", "Mosaic", StartLook::mosaic()),
            ("horizon", "Horizon", StartLook::centered()),
        ]
    }

    /// Two columns: apps on the left, folders and settings on the right.
    fn heritage() -> Self {
        StartLook {
            place: StartPlace::Button,
            side: vec![],
            top: vec![],
            middle: vec![Part::Pinned, Part::Places],
            bottom: vec![Part::Search, Part::Power],
            places: vec![
                Part::User,
                Part::Documents,
                Part::Downloads,
                Part::Pictures,
                Part::Music,
                Part::Videos,
                Part::Space,
                Part::Settings,
                Part::Lock,
            ],
            beside: true,
            button_names: true,
            layout: Layout::List,
            columns: 4,
            rows: 3,
            height: 420.0,
            icon_size: 28.0,
            labels: true,
            colored_tiles: false,
            all_apps: false,
            letters: false,
            recent: 6,
            opacity: 1.0,
            corners: None,
        }
    }

    /// Icons at the side, a list of all apps, and tiles.
    fn mosaic() -> Self {
        StartLook {
            side: vec![
                Part::Space,
                Part::User,
                Part::Documents,
                Part::Pictures,
                Part::Settings,
                Part::Power,
            ],
            middle: vec![Part::Apps, Part::Pinned],
            bottom: vec![],
            button_names: false,
            layout: Layout::Tiles,
            columns: 3,
            height: 480.0,
            icon_size: 32.0,
            letters: true,
            corners: Some(0.0),
            ..StartLook::heritage()
        }
    }

    /// In the middle of the screen: search, pinned apps, and what was used last.
    fn centered() -> Self {
        StartLook {
            place: StartPlace::Button,
            top: vec![Part::Search],
            middle: vec![Part::Pinned, Part::Recent],
            bottom: vec![Part::User, Part::Space, Part::Settings, Part::Power],
            beside: false,
            button_names: false,
            layout: Layout::Grid,
            columns: 6,
            rows: 3,
            icon_size: 32.0,
            letters: true,
            opacity: 1.0,
            ..StartLook::heritage()
        }
    }

    pub fn zone(&self, zone: StartZone) -> &Vec<Part> {
        match zone {
            StartZone::Side => &self.side,
            StartZone::Top => &self.top,
            StartZone::Middle => &self.middle,
            StartZone::Bottom => &self.bottom,
            StartZone::Places => &self.places,
        }
    }

    fn zone_mut(&mut self, zone: StartZone) -> &mut Vec<Part> {
        match zone {
            StartZone::Side => &mut self.side,
            StartZone::Top => &mut self.top,
            StartZone::Middle => &mut self.middle,
            StartZone::Bottom => &mut self.bottom,
            StartZone::Places => &mut self.places,
        }
    }

    /// The large parts only fit in the middle, and a search field needs space.
    pub fn fits(part: Part, zone: StartZone) -> bool {
        match zone {
            StartZone::Middle => part.is_block(),
            StartZone::Side | StartZone::Places => !part.is_block() && part != Part::Search,
            StartZone::Top | StartZone::Bottom => !part.is_block(),
        }
    }

    pub fn has(&self, zone: StartZone, part: Part) -> bool {
        self.zone(zone).contains(&part)
    }

    pub fn has_search(&self) -> bool {
        self.has(StartZone::Top, Part::Search) || self.has(StartZone::Bottom, Part::Search)
    }

    pub fn remove(&mut self, (zone, index): (StartZone, usize)) {
        let parts = self.zone_mut(zone);
        if index < parts.len() {
            parts.remove(index);
        }
    }

    /// Adds a part, or moves it if it comes `from` another place. Where it
    /// doesn't fit, nothing happens.
    pub fn put(
        &mut self,
        part: Part,
        from: Option<(StartZone, usize)>,
        (zone, mut index): (StartZone, usize),
    ) {
        if !StartLook::fits(part, zone) {
            return;
        }
        if let Some(from) = from {
            self.remove(from);
            if from.0 == zone && from.1 < index {
                index -= 1;
            }
        }
        if part == Part::Search {
            // Typing goes to one field only.
            for other in [StartZone::Top, StartZone::Bottom] {
                self.zone_mut(other).retain(|part| *part != Part::Search);
            }
        }
        let parts = self.zone_mut(zone);
        // One of each is enough in the same place.
        if part != Part::Space
            && let Some(old) = parts.iter().position(|other| *other == part)
        {
            parts.remove(old);
            if old < index {
                index -= 1;
            }
        }
        parts.insert(index.min(parts.len()), part);
    }
}

/// Puts tiles next to each other, each in the first gap where it fits. Returns
/// their columns and rows, counted in small tiles.
pub fn place_tiles(sizes: &[(usize, usize)], columns: usize) -> Vec<(usize, usize)> {
    let mut used: Vec<Vec<bool>> = Vec::new();
    let mut places = Vec::new();
    for (width, height) in sizes {
        let width = (*width).min(columns);
        let is_free = |used: &Vec<Vec<bool>>, x: usize, y: usize| {
            (y..y + height).all(|row| {
                used.get(row)
                    .is_none_or(|row| row[x..x + width].iter().all(|used| !used))
            })
        };
        let place = (0..)
            .flat_map(|y| (0..=columns - width).map(move |x| (x, y)))
            .find(|(x, y)| is_free(&used, *x, *y))
            .unwrap_or_default();
        while used.len() < place.1 + height {
            used.push(vec![false; columns]);
        }
        for row in &mut used[place.1..place.1 + height] {
            row[place.0..place.0 + width].fill(true);
        }
        places.push(place);
    }
    places
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_fill_gaps() {
        let (small, medium, wide) = ((1, 1), (2, 2), (4, 2));
        let places = place_tiles(&[medium, wide, small, small, medium], 6);
        assert_eq!(places, [(0, 0), (2, 0), (0, 2), (1, 2), (2, 2)]);
        // Too wide for the menu: it still gets a place.
        assert_eq!(place_tiles(&[medium, wide], 2), [(0, 0), (0, 2)]);
    }

    #[test]
    fn parts_only_go_where_they_fit() {
        let mut look = StartLook::centered();
        look.put(Part::Apps, None, (StartZone::Bottom, 0));
        assert_eq!(look, StartLook::centered());
        // There is one search field, it moves.
        look.put(Part::Search, None, (StartZone::Bottom, 0));
        assert!(look.top.is_empty());
        assert_eq!(look.bottom[0], Part::Search);
        // Moving to the right within the same zone.
        look.put(
            Part::User,
            Some((StartZone::Bottom, 1)),
            (StartZone::Bottom, 5),
        );
        assert_eq!(look.bottom.last(), Some(&Part::User));
        assert_eq!(look.bottom.len(), 5);
    }
}
