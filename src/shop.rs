//! The two training pads use the same client-relative picker but independent files.
use crate::eat::vision::Point;
use std::{fs, path::Path};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shop {
    Speed,
    Solo,
}

impl Shop {
    pub fn for_mode(mode: usize) -> Option<Self> {
        match mode {
            1 => Some(Self::Speed),
            crate::solo::MODE => Some(Self::Solo),
            _ => None,
        }
    }
}
pub fn valid((x, y): Point) -> bool {
    (0..800).contains(&x) && (0..599).contains(&y)
}
pub fn load(path: &Path) -> Option<Point> {
    let data = fs::read_to_string(path).ok()?;
    let (x, y) = data.trim().split_once(' ')?;
    let point = (x.parse().ok()?, y.parse().ok()?);
    valid(point).then_some(point)
}
pub fn save(path: &Path, spot: &mut Option<Point>, next: Option<Point>) -> &'static str {
    if next.is_some_and(|p| !valid(p)) {
        return "Select a point inside the 800 × 599 game.";
    }
    let value = next.map_or_else(String::new, |(x, y)| format!("{x} {y}"));
    if fs::write(path, value).is_err() {
        return "Could not save buy spot";
    }
    *spot = next;
    if next.is_some() {
        "Buy spot saved"
    } else {
        "Buy spot cleared"
    }
}
