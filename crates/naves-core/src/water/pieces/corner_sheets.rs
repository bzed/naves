// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The small sheets that close what hangs at the edges of the sheets of a river. Two straight sheets that meet at an angle
//! leave a notch on the outside, and the corners of the wide sheet stand over the dug channel there with nothing under them.
//! Longer sheets would close it, but where the river falls as well their far corners stand over the water of the next one. A
//! short sheet in the plane of the first one closes the notch instead, turned so that its own edges lie in the bank. Where the
//! next water lies too deep for that, a short sheet starts right at the edge and falls faster, down to that water or into the
//! ground: one sees a rapid and no edge.

use rstar::RTree;

use super::clamp::on_map;
use super::fit::Plate;
use super::keep::DryPlace;
use super::reaches::on_a_road;
use super::streambeds::{ROAD_BESIDE_M, ROAD_UNDER_M};
use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::water::wet::Sheets;

/// How far the end of a sheet has to stand over the ground and over the next water to be closed, in metres.
const CLOSE_FROM_M: f64 = 0.1;

/// How much of that has to go for a sheet to be laid for it, in metres.
const CLOSE_GAIN_M: f64 = 0.05;

/// How far an edge may stand over what is under it unseen, in metres.
const UNSEEN_M: f64 = 0.05;

/// How far under an edge a closing sheet may lie and still hide it, in metres.
const COVERS_M: f64 = 0.08;

/// How far the closing sheet lies under the plane of the one it closes, in metres: two sheets in one plane flicker.
const UNDER_M: f64 = 0.02;

/// The angles to the sheet it closes a closing sheet is tried at, in degrees, and its scales.
const TURNS_DEG: [f64; 11] = [
    0.0, 8.0, -8.0, 16.0, -16.0, 30.0, -30.0, 45.0, -45.0, 60.0, -60.0,
];
const SCALES: [f64; 3] = [0.5, 0.75, 1.0];

/// How far past the end its middle is tried, in metres, and how far to the side, in halves of its width.
const PAST_M: [f64; 3] = [0.0, 1.0, 2.0];
const ASIDE: [f64; 9] = [-1.0, -0.75, -0.5, -0.25, 0.0, 0.25, 0.5, 0.75, 1.0];

/// How much it leans to the side, as rise over run: its far edge is brought into the bank with it.
const LEANS: [f64; 5] = [0.0, 0.03, -0.03, 0.06, -0.06];

/// How much steeper than the sheet it closes a ramp falls, as rise over run: a small sheet that starts right at the edge, under
/// it by [`UNDER_M`], and falls until its other end lies under the next water or in the ground.
const FALLS: [f64; 6] = [0.04, 0.08, 0.15, 0.25, 0.38, 0.5];

/// How far a ramp reaches back under the edge it starts at, in metres.
const RAMP_BACK_M: f64 = 0.1;

/// How many places are read across an end.
const PLACES: u32 = 17;

/// One end of a sheet of a river.
pub(super) struct End {
    /// The middle of the end and the unit direction out of the sheet there.
    pub(super) middle: Pt,
    pub(super) out: Pt,
    /// Half the width of the sheet.
    pub(super) half_width: f64,
    /// Its surface at the end and how much it rises for every metre outwards.
    pub(super) surface: f64,
    pub(super) tan: f64,
    /// How much it rises for every metre to the right, seen outwards.
    pub(super) bank: f64,
    /// Its place in the list of all sheets.
    pub(super) own: usize,
}

impl End {
    /// The four edges of the sheet `plate`, at the place `own` of the list: the end its direction points to, the other one, and
    /// its two sides.
    pub(super) fn all_of(plate: &Plate, own: usize) -> [End; 4] {
        let (dx, dy) = plate.dir;
        let edge = |along: f64, right: f64| {
            let across = along.abs() < 0.5;
            End {
                middle: plate.place(along * plate.half.0, right * plate.half.1),
                out: (along * dx + right * dy, along * dy - right * dx),
                half_width: if across { plate.half.0 } else { plate.half.1 },
                surface: plate.surface
                    + along * plate.half.0 * plate.slope
                    + right * plate.half.1 * plate.bank,
                tan: along * plate.slope + right * plate.bank,
                bank: along * plate.bank - right * plate.slope,
                own,
            }
        };
        [
            edge(1.0, 0.0),
            edge(-1.0, 0.0),
            edge(0.0, 1.0),
            edge(0.0, -1.0),
        ]
    }
}

/// The place `along` metres in `dir` and `left` metres to the left of `p`.
fn from(p: Pt, dir: Pt, along: f64, left: f64) -> Pt {
    (
        p.0 + dir.0 * along - dir.1 * left,
        p.1 + dir.1 * along + dir.0 * left,
    )
}

/// The shares from -1 to 1 the places across an end lie at.
fn across() -> impl Iterator<Item = f64> {
    (0..PLACES).map(|k| 2.0 * f64::from(k) / f64::from(PLACES - 1) - 1.0)
}

/// How far a surface at the height `h` hangs over the ground and over the water at `p`, whichever is higher; of the water all
/// but the sheet `own` counts.
fn hangs(base: &Heightmap, water: &Sheets<'_>, p: Pt, h: f64, own: Option<usize>) -> f64 {
    let over = h - base.sample_game(p.0, p.1);
    if over.is_nan() || over <= UNSEEN_M {
        return 0.0;
    }
    let under = match own {
        Some(own) => water.other_than(p, own),
        None => water.at(p).map(|found| found.0),
    };
    under.map_or(over, |under| over.min(h - under)).max(0.0)
}

/// The sheet of `length_m` times `width_m` metres at scale 1 that closes `end` best, or `None` where the end does not hang or
/// no sheet makes it much better. No sheet lies on a place of `dry`.
pub(super) fn closing(
    base: &Heightmap,
    water: &Sheets<'_>,
    dry: &RTree<DryPlace>,
    end: &End,
    (length_m, width_m): (f64, f64),
) -> Option<Plate> {
    let extent = f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m);
    let places: Vec<(f64, Pt, f64)> = across()
        .map(|share| {
            let p = from(end.middle, end.out, 0.0, share * end.half_width);
            let surface = end.surface - share * end.half_width * end.bank;
            (hangs(base, water, p, surface, Some(end.own)), p, surface)
        })
        .collect();
    let &(worst, notch, surface) = places.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    if worst <= CLOSE_FROM_M {
        return None;
    }
    let mut best = worst - CLOSE_GAIN_M;
    let mut found = None;
    let steepest = super::reaches::river_tan();
    let sizes = SCALES.map(|scale| (length_m * scale / 2.0, width_m * scale / 2.0));
    let mut take = |sheet: Plate| {
        let left = shows(base, water, &sheet, &places, best);
        if left < best
            && corners(&sheet).all(|p| on_map(p, extent))
            && !on_a_road(
                dry,
                (sheet.middle, sheet.dir),
                (sheet.half.0 + ROAD_BESIDE_M, sheet.half.1 + ROAD_BESIDE_M),
                (sheet.surface + ROAD_UNDER_M, sheet.slope, sheet.bank),
            )
        {
            best = left;
            found = Some(sheet);
        }
    };
    let across = || {
        ASIDE
            .into_iter()
            .flat_map(|aside| LEANS.into_iter().map(move |lean| (aside, lean)))
    };
    for turn in TURNS_DEG {
        let (sin, cos) = turn.to_radians().sin_cos();
        let dir = (
            end.out.0 * cos - end.out.1 * sin,
            end.out.1 * cos + end.out.0 * sin,
        );
        let slope = end.tan * cos - end.bank * sin;
        for size in sizes {
            // shorter on the map where it falls
            let half = (size.0 * slope.atan().cos(), size.1);
            for past in PAST_M {
                for (aside, lean) in across() {
                    let left = aside * half.1;
                    let bank = end.tan * sin + end.bank * cos + lean;
                    take(Plate {
                        middle: from(from(notch, end.out, past, 0.0), dir, 0.0, left),
                        dir,
                        half,
                        // it meets the end at the notch
                        surface: surface - UNDER_M + past * end.tan - left * bank,
                        slope,
                        bank,
                    });
                }
            }
        }
    }
    for fall in FALLS {
        let slope = end.tan - fall;
        for size in sizes {
            let half = (size.0 * slope.atan().cos(), size.1);
            let past = half.0 - RAMP_BACK_M;
            for (aside, lean) in across() {
                let left = aside * half.1;
                let bank = end.bank + lean;
                if slope.hypot(bank) <= steepest {
                    take(Plate {
                        middle: from(notch, end.out, past, left),
                        dir: end.out,
                        half,
                        surface: surface - UNDER_M + past * slope - left * bank,
                        slope,
                        bank,
                    });
                }
            }
        }
    }
    found
}

/// The corners of a sheet.
fn corners(sheet: &Plate) -> impl Iterator<Item = Pt> {
    let (middle, dir, half) = (sheet.middle, sheet.dir, sheet.half);
    [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)]
        .into_iter()
        .map(move |(a, b)| from(middle, dir, a * half.0, b * half.1))
}

/// The most that shows with `sheet` laid: of what it leaves of `places`, and of its own edges. Reading stops at `enough`.
fn shows(
    base: &Heightmap,
    water: &Sheets<'_>,
    sheet: &Plate,
    places: &[(f64, Pt, f64)],
    enough: f64,
) -> f64 {
    let half = sheet.half;
    let mut worst: f64 = 0.0;
    for &(hangs, p, surface) in places {
        let (x, y) = (p.0 - sheet.middle.0, p.1 - sheet.middle.1);
        let along = x * sheet.dir.0 + y * sheet.dir.1;
        let left = y * sheet.dir.0 - x * sheet.dir.1;
        let here = sheet.surface + along * sheet.slope - left * sheet.bank;
        if along.abs() > half.0 || left.abs() > half.1 || here < surface - COVERS_M {
            worst = worst.max(hangs);
        }
    }
    for share in across() {
        for end in [-1.0, 1.0] {
            for (along, left) in [
                (end * half.0, share * half.1),
                (share * half.0, end * half.1),
            ] {
                if worst >= enough {
                    return worst;
                }
                let h = sheet.surface + along * sheet.slope - left * sheet.bank;
                let p = from(sheet.middle, sheet.dir, along, left);
                worst = worst.max(hangs(base, water, p, h, None));
            }
        }
    }
    worst
}
