// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The boxes of many lines in a tree: which of them come near a place, without asking every line of the map.

use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

type Pt = (f64, f64);

/// A box: least x, least y, greatest x, greatest y.
pub type Bounds = (f64, f64, f64, f64);

type Entry = GeomWithData<Rectangle<[f64; 2]>, usize>;

/// Far outside any map, so that a coordinate that is no place still has a box, in metres.
const FAR_M: f64 = 1e12;

/// The boxes of lines, each known by its number.
#[derive(Debug)]
pub struct Boxes(RTree<Entry>);

/// The box of `line` widened by `margin` on every side; its least is above its greatest for a line without a point.
#[must_use]
pub fn bounds_of(line: &[Pt], margin: f64) -> Bounds {
    line.iter().fold(
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
        |(left, bottom, right, top), p| {
            (
                left.min(p.0 - margin),
                bottom.min(p.1 - margin),
                right.max(p.0 + margin),
                top.max(p.1 + margin),
            )
        },
    )
}

impl Boxes {
    /// The boxes of `lines`, numbered in their order. A line without a point has none and is never found.
    #[must_use]
    pub fn of<'a>(lines: impl Iterator<Item = &'a [Pt]>) -> Boxes {
        Boxes(RTree::bulk_load(
            lines
                .enumerate()
                .filter_map(|(k, line)| entry(k, line))
                .collect(),
        ))
    }

    /// Takes the line `k` from `was` to `now`.
    pub fn moved(&mut self, k: usize, was: &[Pt], now: &[Pt]) {
        if let Some(entry) = entry(k, was) {
            self.0.remove(&entry);
        }
        if let Some(entry) = entry(k, now) {
            self.0.insert(entry);
        }
    }

    /// The numbers of the lines whose box meets or touches `bounds`, in ascending order.
    #[must_use]
    pub fn near(&self, bounds: Bounds) -> Vec<usize> {
        let (left, bottom, right, top) = bounds;
        if !(left <= right && bottom <= top) {
            return Vec::new();
        }
        let area = AABB::from_corners([left, bottom], [right, top]);
        let mut found: Vec<usize> = self
            .0
            .locate_in_envelope_intersecting(area)
            .map(|entry| entry.data)
            .collect();
        found.sort_unstable();
        found
    }
}

fn entry(k: usize, line: &[Pt]) -> Option<Entry> {
    let (left, bottom, right, top) = bounds_of(line, 0.0);
    let at = |x: f64| x.clamp(-FAR_M, FAR_M);
    (left <= right && bottom <= top).then(|| {
        GeomWithData::new(
            Rectangle::from_corners([at(left), at(bottom)], [at(right), at(top)]),
            k,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The boxes find the lines a look at every one finds, in the same order, also after one of them moved.
    #[test]
    fn the_boxes_find_every_line_near_a_window() {
        let line = |k: u16, by: f64| -> Vec<Pt> {
            let at = f64::from(k);
            let (x, y) = ((at * 37.0) % 900.0 + by, (at * 91.0) % 700.0);
            vec![(x, y), (x + 30.0, y + 5.0), (x + 10.0, y - 45.0)]
        };
        let mut lines: Vec<Vec<Pt>> = (0..200).map(|k| line(k, 0.0)).collect();
        lines.push(Vec::new());
        let mut boxes = Boxes::of(lines.iter().map(Vec::as_slice));
        for k in 0..40_u16 {
            let next = line(k, 300.0);
            let old = std::mem::replace(&mut lines[usize::from(k)], next);
            boxes.moved(usize::from(k), &old, &lines[usize::from(k)]);
            let at = f64::from(k) * 20.0;
            let bounds = (at, at * 0.5, at + 120.0, at * 0.5 + 80.0);
            let every: Vec<usize> = (0..lines.len())
                .filter(|&k| {
                    let of = bounds_of(&lines[k], 0.0);
                    of.0 <= bounds.2 && bounds.0 <= of.2 && of.1 <= bounds.3 && bounds.1 <= of.3
                })
                .collect();
            assert_eq!(boxes.near(bounds), every);
        }
    }
}
