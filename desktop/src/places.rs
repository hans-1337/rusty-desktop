// SPDX-License-Identifier: GPL-3.0-only

//! Where the icons of the desktop are, on one monitor or on many.
//!
//! A file belongs to the main monitor or to another one with a name. While that
//! other one isn't connected, its files are on the main monitor. They go back
//! when it is there again.

use std::{collections::HashMap, fs, io, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{config, files::state_folder};

/// The column and the row of an icon.
pub type Place = (usize, usize);
/// Where the user put the icons, by the name of the file.
pub type Spots = HashMap<String, Spot>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Saved", into = "Saved")]
pub struct Spot {
    /// The plug of the monitor, like "DP-1". Nothing means the main one,
    /// whichever that is.
    pub screen: String,
    pub place: Place,
}

/// In the file, those on the main monitor are only [column, row].
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Saved {
    Main(usize, usize),
    Other(usize, usize, String),
}

impl From<Saved> for Spot {
    fn from(saved: Saved) -> Self {
        let (column, row, screen) = match saved {
            Saved::Main(column, row) => (column, row, String::new()),
            Saved::Other(column, row, screen) => (column, row, screen),
        };
        Spot {
            screen,
            place: (column, row),
        }
    }
}

impl From<Spot> for Saved {
    fn from(Spot { screen, place }: Spot) -> Self {
        match screen.is_empty() {
            true => Saved::Main(place.0, place.1),
            false => Saved::Other(place.0, place.1, screen),
        }
    }
}

/// A monitor with icons on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Its plug.
    pub name: String,
    /// How many columns and rows of icons there is space for.
    pub grid: Place,
}

/// Where an icon is now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    /// The position in the list of monitors.
    pub screen: usize,
    pub place: Place,
}

/// Everything the user didn't put somewhere fills the free places, column by
/// column from the top left.
pub fn arrange(wanted: &[Option<Place>], (columns, rows): Place) -> Vec<Place> {
    let mut used = Vec::new();
    let mut result: Vec<Option<Place>> = Vec::new();
    for place in wanted {
        // The screen may be smaller now.
        let place =
            place.filter(|place| place.0 < columns && place.1 < rows && !used.contains(place));
        used.extend(place);
        result.push(place);
    }
    let mut free = (0..)
        .map(|index| (index / rows.max(1), index % rows.max(1)))
        .filter(|place| !used.contains(place));
    (result.into_iter())
        .map(|place| place.or_else(|| free.next()).unwrap_or_default())
        .collect()
}

/// Spreads the files over all monitors. `main` is a position in `screens`.
pub fn spread(names: &[String], spots: &Spots, screens: &[Screen], main: usize) -> Vec<Shown> {
    let wanted: Vec<(usize, Option<Place>)> = (names.iter())
        .map(|name| match spots.get(name) {
            Some(spot) if spot.screen.is_empty() => (main, Some(spot.place)),
            Some(spot) => match find(screens, &spot.screen) {
                Some(screen) => (screen, Some(spot.place)),
                // It isn't connected, and its places say nothing about this one.
                None => (main, None),
            },
            None => (main, None),
        })
        .collect();
    let mut shown = vec![Shown::default(); names.len()];
    for (index, screen) in screens.iter().enumerate() {
        let here = |(_, (screen, _)): &(usize, &(usize, Option<Place>))| *screen == index;
        let (files, places): (Vec<usize>, Vec<_>) = (wanted.iter().enumerate())
            .filter(here)
            .map(|(file, (_, place))| (file, *place))
            .unzip();
        for (file, place) in files.into_iter().zip(arrange(&places, screen.grid)) {
            shown[file] = Shown {
                screen: index,
                place,
            };
        }
    }
    shown
}

/// Remembers the places of files that have none yet, which are on the main
/// monitor. The others keep theirs, even if they are shown somewhere else at the
/// moment: their monitor may be off, or two of them had to share one.
pub fn keep_new(spots: &mut Spots, names: &[String], shown: &[Shown]) {
    for (name, shown) in names.iter().zip(shown) {
        spots.entry(name.clone()).or_insert_with(|| Spot {
            screen: String::new(),
            place: shown.place,
        });
    }
}

pub fn find(screens: &[Screen], name: &str) -> Option<usize> {
    screens.iter().position(|screen| screen.name == name)
}

/// The free place that is the nearest to the wanted one, unless all are used.
pub fn nearest_free(wanted: Place, used: &[Place], (columns, rows): Place) -> Option<Place> {
    let distance = |place: &Place| {
        let (x, y) = (place.0.abs_diff(wanted.0), place.1.abs_diff(wanted.1));
        x * x + y * y
    };
    (0..columns)
        .flat_map(|column| (0..rows).map(move |row| (column, row)))
        .filter(|place| !used.contains(place))
        .min_by_key(distance)
}

fn file() -> PathBuf {
    state_folder().join("icons.json")
}

pub fn load() -> Spots {
    let text = match fs::read_to_string(file()) {
        Ok(text) => text,
        Err(err) => {
            if err.kind() != io::ErrorKind::NotFound {
                eprintln!("Couldn't read where the icons are: {err}");
            }
            return Spots::new();
        }
    };
    serde_json::from_str(&text).unwrap_or_else(|err| {
        eprintln!("Nobody knows where the icons were: {err}");
        Spots::new()
    })
}

pub fn save(spots: &Spots) {
    let result = serde_json::to_string(spots)
        .map_err(io::Error::other)
        .and_then(|text| config::write(&file(), &text));
    if let Err(err) = result {
        eprintln!("Couldn't save where the icons are: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn spot(screen: &str, place: Place) -> Spot {
        Spot {
            screen: screen.into(),
            place,
        }
    }

    fn screens() -> [Screen; 2] {
        let screen = |name: &str, grid| Screen {
            name: name.into(),
            grid,
        };
        [screen("DP-1", (10, 5)), screen("DP-2", (6, 3))]
    }

    fn at(screen: usize, place: Place) -> Shown {
        Shown { screen, place }
    }

    #[test]
    fn icons_fill_the_free_places() {
        let grid = (3, 2);
        let all = arrange(&[None; 4], grid);
        assert_eq!(all, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        // One of them is outside of the screen.
        let all = arrange(&[Some((9, 9)), None, Some((0, 0)), None], grid);
        assert_eq!(all, [(0, 1), (1, 0), (0, 0), (1, 1)]);
        // Two files can't be in one place.
        let all = arrange(&[Some((2, 1)), Some((2, 1))], grid);
        assert_eq!(all, [(2, 1), (0, 0)]);
        // More files than places.
        assert_eq!(arrange(&[None; 4], (1, 1)).last(), Some(&(3, 0)));
        arrange(&[None; 4], (0, 0));
    }

    #[test]
    fn files_are_on_their_monitor() {
        let names = names(&["a", "b", "c"]);
        let spots = Spots::from([
            ("a".into(), spot("DP-2", (1, 1))),
            // The same place, but on another monitor.
            ("b".into(), spot("", (1, 1))),
        ]);
        let shown = spread(&names, &spots, &screens(), 0);
        assert_eq!(shown, [at(1, (1, 1)), at(0, (1, 1)), at(0, (0, 0))]);
    }

    #[test]
    fn files_follow_the_main_monitor() {
        let names = names(&["a", "b"]);
        let spots = Spots::from([("a".into(), spot("", (2, 2)))]);
        let shown = spread(&names, &spots, &screens(), 1);
        assert_eq!(shown, [at(1, (2, 2)), at(1, (0, 0))]);
    }

    #[test]
    fn files_of_a_missing_monitor_are_on_the_main_one() {
        let names = names(&["a", "b"]);
        let spots = Spots::from([
            ("a".into(), spot("HDMI-A-1", (0, 0))),
            ("b".into(), spot("", (0, 0))),
        ]);
        // The one that was there already keeps its place.
        let shown = spread(&names, &spots, &screens(), 0);
        assert_eq!(shown, [at(0, (0, 1)), at(0, (0, 0))]);
        // No monitor at all.
        assert_eq!(spread(&names, &spots, &[], 0).len(), 2);
    }

    #[test]
    fn everything_is_back_after_a_monitor_was_off() {
        let mut names = names(&["a", "b"]);
        let mut spots = Spots::from([
            ("a".into(), spot("", (0, 0))),
            ("b".into(), spot("DP-2", (0, 0))),
        ]);
        let before = spread(&names, &spots, &screens(), 0);
        // DP-1 is off, so both are on the same one. Then a file appears there.
        let left = &screens()[1..];
        names.push("new".into());
        let shown = spread(&names, &spots, left, 0);
        assert_eq!(shown, [at(0, (0, 0)), at(0, (0, 1)), at(0, (0, 2))]);
        keep_new(&mut spots, &names, &shown);
        let after = spread(&names, &spots, &screens(), 0);
        assert_eq!(after[..2], before);
        assert_eq!(after[2], at(0, (0, 2)));
    }

    #[test]
    fn the_nearest_place_is_found() {
        let grid = (3, 3);
        assert_eq!(nearest_free((1, 1), &[], grid), Some((1, 1)));
        let used = [(1, 1), (0, 1), (1, 0), (1, 2)];
        assert_eq!(nearest_free((1, 1), &used, grid), Some((2, 1)));
        assert_eq!(nearest_free((0, 0), &[(0, 0)], (1, 1)), None);
        // From a larger monitor.
        assert_eq!(nearest_free((9, 9), &[], grid), Some((2, 2)));
    }

    #[test]
    fn places_from_before_still_work() {
        let old = r#"{"a":[3,4]}"#;
        let spots: Spots = serde_json::from_str(old).unwrap();
        assert_eq!(spots["a"], spot("", (3, 4)));
        assert_eq!(serde_json::to_string(&spots).unwrap(), old);
        let spots = Spots::from([("b".into(), spot("DP-2", (1, 0)))]);
        let text = serde_json::to_string(&spots).unwrap();
        assert_eq!(text, r#"{"b":[1,0,"DP-2"]}"#);
        assert_eq!(serde_json::from_str::<Spots>(&text).unwrap(), spots);
    }
}
