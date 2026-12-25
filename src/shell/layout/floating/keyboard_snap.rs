// SPDX-License-Identifier: GPL-3.0-only

//! The rules for snapping windows with Super + arrow keys, like on Windows.
//!
//! This file only decides *what* should happen. To change a rule, edit the
//! table in [`next`]. `Shell::snap_focused_window` then does the actual work.

use super::TiledCorners::{self, *};
use crate::shell::Direction;

/// How a window is placed right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Not snapped anywhere.
    Free,
    Maximized,
    /// Fills one half or one corner of the screen.
    Snapped(TiledCorners),
}

/// What an arrow key should do to the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapAction {
    /// Fill one half or one corner of the screen.
    Snap(TiledCorners),
    Maximize,
    Minimize,
    /// Go back to the size and position from before.
    Restore,
    /// Leave the window alone.
    Keep,
}

/// Looks up what pressing Super + `direction` does to a window.
pub fn next(placement: Placement, direction: Direction) -> SnapAction {
    use Placement::*;
    use SnapAction::*;

    match (direction, placement) {
        (Direction::Left, Free | Maximized) => Snap(Left),
        (Direction::Left, Snapped(Right)) => Restore,
        (Direction::Left, Snapped(Top | TopRight)) => Snap(TopLeft),
        (Direction::Left, Snapped(Bottom | BottomRight)) => Snap(BottomLeft),
        // Already at the left edge: continue from the right one.
        (Direction::Left, Snapped(Left)) => Snap(Right),
        (Direction::Left, Snapped(TopLeft)) => Snap(TopRight),
        (Direction::Left, Snapped(BottomLeft)) => Snap(BottomRight),

        (Direction::Right, Free | Maximized) => Snap(Right),
        (Direction::Right, Snapped(Left)) => Restore,
        (Direction::Right, Snapped(Top | TopLeft)) => Snap(TopRight),
        (Direction::Right, Snapped(Bottom | BottomLeft)) => Snap(BottomRight),
        // Already at the right edge: continue from the left one.
        (Direction::Right, Snapped(Right)) => Snap(Left),
        (Direction::Right, Snapped(TopRight)) => Snap(TopLeft),
        (Direction::Right, Snapped(BottomRight)) => Snap(BottomLeft),

        (Direction::Up, Free) => Maximize,
        (Direction::Up, Maximized) => Keep,
        (Direction::Up, Snapped(Left)) => Snap(TopLeft),
        (Direction::Up, Snapped(Right)) => Snap(TopRight),
        (Direction::Up, Snapped(BottomLeft)) => Snap(Left),
        (Direction::Up, Snapped(BottomRight)) => Snap(Right),
        (Direction::Up, Snapped(Bottom)) => Restore,
        (Direction::Up, Snapped(Top | TopLeft | TopRight)) => Maximize,

        (Direction::Down, Free) => Minimize,
        (Direction::Down, Maximized) => Restore,
        (Direction::Down, Snapped(Left)) => Snap(BottomLeft),
        (Direction::Down, Snapped(Right)) => Snap(BottomRight),
        (Direction::Down, Snapped(TopLeft)) => Snap(Left),
        (Direction::Down, Snapped(TopRight)) => Snap(Right),
        (Direction::Down, Snapped(Top)) => Restore,
        (Direction::Down, Snapped(Bottom | BottomLeft | BottomRight)) => Minimize,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Presses several keys in a row, starting with a free window.
    fn press(keys: &[Direction]) -> SnapAction {
        let mut placement = Placement::Free;
        let mut last = SnapAction::Keep;
        for key in keys {
            last = next(placement, *key);
            placement = match last {
                SnapAction::Snap(corners) => Placement::Snapped(corners),
                SnapAction::Maximize => Placement::Maximized,
                SnapAction::Restore | SnapAction::Minimize => Placement::Free,
                SnapAction::Keep => placement,
            };
        }
        last
    }

    #[test]
    fn halves() {
        assert_eq!(press(&[Direction::Left]), SnapAction::Snap(Left));
        assert_eq!(press(&[Direction::Right]), SnapAction::Snap(Right));
    }

    #[test]
    fn all_four_corners() {
        use Direction as D;
        assert_eq!(press(&[D::Left, D::Up]), SnapAction::Snap(TopLeft));
        assert_eq!(press(&[D::Left, D::Down]), SnapAction::Snap(BottomLeft));
        assert_eq!(press(&[D::Right, D::Up]), SnapAction::Snap(TopRight));
        assert_eq!(press(&[D::Right, D::Down]), SnapAction::Snap(BottomRight));
    }

    #[test]
    fn opposite_key_undoes_a_half() {
        use Direction as D;
        assert_eq!(press(&[D::Left, D::Right]), SnapAction::Restore);
        assert_eq!(press(&[D::Right, D::Left]), SnapAction::Restore);
    }

    #[test]
    fn corners_grow_back_to_halves() {
        use Direction as D;
        assert_eq!(press(&[D::Left, D::Up, D::Down]), SnapAction::Snap(Left));
        assert_eq!(press(&[D::Right, D::Down, D::Up]), SnapAction::Snap(Right));
    }

    #[test]
    fn up_and_down_on_a_free_window() {
        use Direction as D;
        assert_eq!(press(&[D::Up]), SnapAction::Maximize);
        assert_eq!(press(&[D::Up, D::Up]), SnapAction::Keep);
        assert_eq!(press(&[D::Up, D::Down]), SnapAction::Restore);
        assert_eq!(press(&[D::Down]), SnapAction::Minimize);
    }
}
