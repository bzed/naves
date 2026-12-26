// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sheets of the rivers fitted to each other. The chain lays every sheet level across, through the profile at both ends of
//! its span. Where a falling river bends, the planes of two such sheets differ at their joint: the wide end of the one stands
//! over the other on the outside of the bend, and one sees its edge. Here the sheets are tilted, leant, moved a little and
//! narrowed one after the other, each time to where the least of its own edges and of those of its neighbours shows, until none
//! gets better. What was wet along the line of the river has to stay wet.

use rayon::prelude::*;

use crate::corridor::Pt;
use crate::heightmap::Heightmap;
use crate::water::wet::WaterSheet;

/// How far an edge may stand over the ground, and over the water beside it, unseen, in metres: a little less than what is told
/// as a corner that shows.
const GROUND_FREE_M: f64 = 0.04;
const WATER_FREE_M: f64 = 0.08;

/// How far an edge may stand over other water once no larger step is left ([`settle`]), in metres: a step of a few centimetres
/// is still seen as a thin line across the river.
const LINE_FREE_M: f64 = 0.02;

/// How much more a step over [`WATER_FREE_M`] costs than a low one while the low ones are mended: none is to come back.
const HIGH_STEP: f64 = 5.0;

/// What a metre of a low step costs for every metre of its height.
const LOW_STEP: f64 = 4.0;

/// How far past its edge a sheet still hides that of another, in metres.
const TOUCH_M: f64 = 0.05;

/// How far apart the places along an edge are read, in metres, and while the low steps are mended.
const EDGE_STEP_M: f64 = 1.0;
const LOW_EDGE_STEP_M: f64 = 0.5;

/// What a metre of an edge that shows costs, besides the height it shows by: a low edge is seen as well.
const EDGE_SHOWN: f64 = 0.15;

/// How far apart the places are that have to stay wet, in metres; what one costs that does not, on the line of the river and
/// elsewhere; and how deep the water has to stay on the line.
const WET_STEP_M: f64 = 2.0;
const DRY_ON_THE_LINE: f64 = 4.0;
const DRY_ELSEWHERE: f64 = 0.15;
const LINE_DEPTH_M: f64 = 0.15;

/// How far a sheet may be moved from where it was laid, raised over it and taken down under it, in metres.
pub(super) const MOVED_MAX_M: f64 = 3.0;
const RAISED_MAX_M: f64 = 0.3;
const LOWERED_MAX_M: f64 = 1.2;

/// What a metre of raising and of lowering costs, and how much better a sheet has to get to be moved at all.
const RAISED: f64 = 0.6;
const LOWERED: f64 = 0.15;
const BETTER: f64 = 0.03;

/// How far a sheet may lean to the side and rise along the river, as rise over run.
const LEAN_MAX: f64 = 0.45;
const RISE_MAX: f64 = 0.0;

/// How often all sheets are gone through at most.
const ROUNDS: usize = 12;

/// How much a sheet is changed at a time: its height in metres, its slope and its lean, its direction in degrees, its place in
/// metres, and its size.
const HEIGHTS_M: [f64; 8] = [0.05, -0.05, 0.1, -0.1, 0.2, -0.2, 0.4, -0.4];
const TILTS: [f64; 8] = [0.01, -0.01, 0.03, -0.03, 0.08, -0.08, 0.16, -0.16];
const TURNS_DEG: [f64; 6] = [3.0, -3.0, 8.0, -8.0, 20.0, -20.0];
const PLACES_M: [f64; 6] = [0.4, -0.4, 1.0, -1.0, 2.0, -2.0];
const SIZES: [f64; 4] = [0.88, 1.0 / 0.88, 0.7, 1.0 / 0.7];

/// A sheet as a plane over a rectangle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Plate {
    /// Its middle and the unit direction of its length.
    pub(super) middle: Pt,
    pub(super) dir: Pt,
    /// Half its length and width, in metres.
    pub(super) half: (f64, f64),
    /// Its surface at the middle, and how much it rises for every metre along and to the right.
    pub(super) surface: f64,
    pub(super) slope: f64,
    pub(super) bank: f64,
}

impl Plate {
    /// Its surface over `p`, where it reaches there or within `past` metres.
    fn at(&self, p: Pt, past: f64) -> Option<f64> {
        let (x, y) = (p.0 - self.middle.0, p.1 - self.middle.1);
        let along = x * self.dir.0 + y * self.dir.1;
        let right = x * self.dir.1 - y * self.dir.0;
        (along.abs() <= self.half.0 + past && right.abs() <= self.half.1 + past)
            .then_some(self.surface + along * self.slope + right * self.bank)
    }

    /// The place `along` metres on and `right` metres to the right of its middle.
    pub(super) fn place(&self, along: f64, right: f64) -> Pt {
        (
            self.middle.0 + self.dir.0 * along + self.dir.1 * right,
            self.middle.1 + self.dir.1 * along - self.dir.0 * right,
        )
    }

    /// Itself in the plane of `other`.
    fn in_plane_of(&self, other: &Plate) -> Plate {
        let (x, y) = (
            self.middle.0 - other.middle.0,
            self.middle.1 - other.middle.1,
        );
        let along = x * other.dir.0 + y * other.dir.1;
        let right = x * other.dir.1 - y * other.dir.0;
        // the slope of the other plane to the east and to the north
        let east = other.slope * other.dir.0 + other.bank * other.dir.1;
        let north = other.slope * other.dir.1 - other.bank * other.dir.0;
        let slope = east * self.dir.0 + north * self.dir.1;
        Plate {
            surface: other.surface + along * other.slope + right * other.bank,
            slope,
            bank: east * self.dir.1 - north * self.dir.0,
            half: self.half_at(slope),
            ..*self
        }
    }

    /// Half its length and width on the map where it falls by `slope`: the steeper it lies, the less of the map it covers.
    fn half_at(&self, slope: f64) -> (f64, f64) {
        let shorter = 1.0_f64.hypot(self.slope) / 1.0_f64.hypot(slope);
        (self.half.0 * shorter, self.half.1)
    }

    /// Itself tilted to `slope` and `bank` about the place `along` and `right`, in halves of its size.
    fn tilted(&self, slope: f64, bank: f64, (along, right): (f64, f64)) -> Plate {
        Plate {
            surface: self.surface
                + along * self.half.0 * (self.slope - slope)
                + right * self.half.1 * (self.bank - bank),
            slope,
            bank,
            half: self.half_at(slope),
            ..*self
        }
    }

    /// The scale of its sheet against that of `given`.
    pub(super) fn size_against(&self, given: &Plate) -> f64 {
        self.half.0 * 1.0_f64.hypot(self.slope)
            / (given.half.0 * 1.0_f64.hypot(given.slope)).max(1e-6)
    }

    fn radius(&self) -> f64 {
        self.half.0.hypot(self.half.1)
    }
}

/// A sheet to be fitted.
#[derive(Debug, Clone)]
pub(super) struct Fitted {
    /// How it lies.
    pub(super) plate: Plate,
    /// The most its rectangle may be scaled by, down and up, from what it is given as; `None` for one that stays as it is.
    pub(super) sizes: Option<(f64, f64)>,
    /// Half the width of one of its rows, where it is made of some side by side: it may be cut down to one.
    pub(super) row: Option<f64>,
    /// Whether it lies along the river and may not rise with it.
    pub(super) along: bool,
    /// Whether it may be left out.
    pub(super) spare: bool,
    /// Whether it was left out.
    pub(super) gone: bool,
    /// The ends of the stretch of the river it was laid for.
    pub(super) span: Option<(Pt, Pt)>,
}

impl Fitted {
    /// The water `sheet`, which stays as it is.
    pub(super) fn fixed(sheet: &WaterSheet) -> Fitted {
        Fitted {
            plate: Plate {
                middle: sheet.centre,
                dir: sheet.along,
                half: (sheet.half_length_m, sheet.half_width_m),
                surface: sheet.surface_m,
                slope: sheet.slope,
                bank: sheet.bank,
            },
            sizes: None,
            row: None,
            along: false,
            spare: false,
            gone: false,
            span: None,
        }
    }

    /// A small sheet that closes the end of another; `sizes` as its field.
    pub(super) fn closing(plate: Plate, sizes: (f64, f64)) -> Fitted {
        Fitted {
            plate,
            sizes: Some(sizes),
            row: None,
            along: false,
            spare: true,
            gone: false,
            span: None,
        }
    }

    /// Its water, of no size where it is left out.
    pub(super) fn water(&self) -> WaterSheet {
        let plate = &self.plate;
        WaterSheet {
            water: String::new(),
            centre: plate.middle,
            along: plate.dir,
            half_length_m: if self.gone { -1.0 } else { plate.half.0 },
            half_width_m: plate.half.1,
            surface_m: plate.surface,
            slope: plate.slope,
            bank: plate.bank,
        }
    }
}

/// A place that has to stay wet.
#[derive(Debug, Clone, Copy)]
struct Wet {
    at: Pt,
    ground: f64,
    line: bool,
}

/// A sheet, by its place in the list, that is looked at as if it lay so, or as if it were left out.
type Tried = Option<(usize, Option<Plate>)>;

/// Everything the sheets are fitted in.
struct Scene<'a> {
    base: &'a Heightmap,
    extent: f64,
    /// Whether the low steps between the sheets are mended ([`settle`]).
    low: bool,
    sheets: Vec<Fitted>,
    given: Vec<Plate>,
    /// The sheets near each one.
    near: Vec<Vec<usize>>,
    /// The places near each one that have to stay wet.
    wet: Vec<Vec<Wet>>,
}

impl Scene<'_> {
    /// The sheet at the place `index` as it lies, or as it would where it is the one of `tried`; `None` for one left out.
    fn plate(&self, index: usize, tried: Tried) -> Option<Plate> {
        match tried {
            Some((own, plate)) if own == index => plate,
            _ => {
                let sheet = self.sheets.get(index)?;
                (!sheet.gone).then_some(sheet.plate)
            }
        }
    }

    /// The highest water over `p` among the sheets `of`, but not that of `own`.
    fn water(&self, of: &[usize], own: usize, p: Pt, past: f64, tried: Tried) -> f64 {
        let mut best = f64::NEG_INFINITY;
        for &index in of {
            if index == own {
                continue;
            }
            if let Some(surface) = self.plate(index, tried).and_then(|plate| plate.at(p, past)) {
                best = best.max(surface);
            }
        }
        best
    }

    /// What the edges of the sheet `own` cost.
    fn edges(&self, own: usize, tried: Tried) -> f64 {
        let (Some(plate), Some(near)) = (self.plate(own, tried), self.near.get(own)) else {
            return 0.0;
        };
        let edge_step = if self.low {
            LOW_EDGE_STEP_M
        } else {
            EDGE_STEP_M
        };
        let mut cost = 0.0;
        for (length, across) in [(plate.half.0, false), (plate.half.1, true)] {
            let steps = (2.0 * length / edge_step).ceil().clamp(2.0, 200.0);
            let metres = 2.0 * length / steps;
            let mut k = 0.0;
            while k <= steps {
                let share = 2.0 * k / steps - 1.0;
                k += 1.0;
                for end in [-1.0, 1.0] {
                    let (along, right) = if across {
                        (end * plate.half.0, share * plate.half.1)
                    } else {
                        (share * plate.half.0, end * plate.half.1)
                    };
                    let p = plate.place(along, right);
                    if !super::clamp::on_map(p, self.extent) {
                        continue;
                    }
                    let height = plate.surface + along * plate.slope + right * plate.bank;
                    let over = height - self.base.sample_game(p.0, p.1);
                    if over.is_nan() || over <= GROUND_FREE_M {
                        continue;
                    }
                    // a slit between two sheets is a line as well
                    let (past, free) = match self.low {
                        true => (0.0, LINE_FREE_M),
                        false => (TOUCH_M, WATER_FREE_M),
                    };
                    let step = height - self.water(near, own, p, past, tried);
                    let shown = EDGE_SHOWN + over.min(step);
                    if step > WATER_FREE_M {
                        cost += metres * shown * if self.low { HIGH_STEP } else { 1.0 };
                    } else if step > free {
                        // half as high is half as bad
                        cost += metres * step * LOW_STEP;
                    }
                }
            }
        }
        cost
    }

    /// What it costs that the places near the sheet `own` are dry now.
    fn dried(&self, own: usize, tried: Tried) -> f64 {
        let (Some(wet), Some(near)) = (self.wet.get(own), self.near.get(own)) else {
            return 0.0;
        };
        let mut cost = 0.0;
        for place in wet {
            let depth = self.water(near, usize::MAX, place.at, 0.0, tried) - place.ground;
            cost += match place.line {
                true => DRY_ON_THE_LINE * (1.0 - depth / LINE_DEPTH_M).clamp(0.0, 1.0),
                false if depth <= super::super::wet::SEEN_M => DRY_ELSEWHERE,
                false => 0.0,
            };
        }
        cost
    }

    /// What everything costs that the sheet `own` has a part in, where it lies as `plate`, or is left out.
    fn cost(&self, own: usize, plate: Option<Plate>) -> f64 {
        let Some(given) = self.given.get(own) else {
            return f64::INFINITY;
        };
        let tried = Some((own, plate));
        let raised = plate.map_or(0.0, |plate| plate.surface - given.surface);
        let near = self.near.get(own).map_or(&[][..], Vec::as_slice);
        let edges: f64 = near.iter().map(|&index| self.edges(index, tried)).sum();
        edges + self.dried(own, tried) + RAISED * raised.max(0.0) + LOWERED * (-raised).max(0.0)
    }

    /// Whether the sheet `own` may lie as `plate`.
    fn allowed(&self, own: usize, plate: &Plate) -> bool {
        let Some((sheet, given)) = self.sheets.get(own).zip(self.given.get(own)) else {
            return false;
        };
        let Some((least, most)) = sheet.sizes else {
            return false;
        };
        let moved = (plate.middle.0 - given.middle.0).hypot(plate.middle.1 - given.middle.1);
        // the height it was given at its middle now
        let there = given
            .at(plate.middle, f64::INFINITY)
            .unwrap_or(given.surface);
        let size = plate.size_against(given);
        let steepest = super::reaches::river_tan();
        moved <= MOVED_MAX_M
            && (least - 1e-9..=most + 1e-9).contains(&size)
            && plate.surface - there <= RAISED_MAX_M
            && there - plate.surface <= LOWERED_MAX_M
            && plate.bank.abs() <= LEAN_MAX
            && plate.slope.hypot(plate.bank) <= steepest.max(given.slope.hypot(given.bank)) + 1e-9
            && (!sheet.along || plate.slope <= RISE_MAX.max(given.slope))
            && [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)]
                .into_iter()
                .all(|(a, b)| {
                    super::clamp::on_map(
                        plate.place(a * plate.half.0, b * plate.half.1),
                        self.extent,
                    )
                })
    }

    /// The ways the sheet `own` may be changed.
    fn ways(&self, own: usize, out: &mut Vec<Option<Plate>>) {
        let mut out = |way: Plate| out.push(Some(way));
        let Some((plate, row)) = self.sheets.get(own).map(|sheet| (sheet.plate, sheet.row)) else {
            return;
        };
        let near = self.near.get(own).map_or(&[][..], Vec::as_slice);
        for other in near.iter().filter(|&&index| index != own) {
            let Some(other) = self.sheets.get(*other).filter(|sheet| !sheet.gone) else {
                continue;
            };
            let touching = plate.radius() + other.plate.radius()
                > (plate.middle.0 - other.plate.middle.0)
                    .hypot(plate.middle.1 - other.plate.middle.1);
            if touching {
                let taken = plate.in_plane_of(&other.plate);
                out(taken);
                // half way to it
                out(Plate {
                    surface: f64::midpoint(plate.surface, taken.surface),
                    slope: f64::midpoint(plate.slope, taken.slope),
                    bank: f64::midpoint(plate.bank, taken.bank),
                    ..plate
                });
            }
        }
        for by in HEIGHTS_M {
            out(Plate {
                surface: plate.surface + by,
                ..plate
            });
        }
        for by in TILTS {
            for about in [-1.0, 0.0, 1.0] {
                out(plate.tilted(plate.slope + by, plate.bank, (about, 0.0)));
                out(plate.tilted(plate.slope, plate.bank + by, (0.0, about)));
            }
        }
        for turn in TURNS_DEG {
            let (sin, cos) = turn.to_radians().sin_cos();
            let turned = Plate {
                dir: (
                    plate.dir.0 * cos - plate.dir.1 * sin,
                    plate.dir.1 * cos + plate.dir.0 * sin,
                ),
                ..plate
            };
            // the plane stays, only its rectangle turns
            out(turned.in_plane_of(&plate));
        }
        for by in PLACES_M {
            for (along, right) in [(by, 0.0), (0.0, by)] {
                let moved = Plate {
                    middle: plate.place(along, right),
                    ..plate
                };
                out(moved.in_plane_of(&plate));
            }
        }
        let halves = SIZES.map(|by| (plate.half.0 * by, plate.half.1 * by));
        let one_row = row
            .zip(self.given.get(own))
            .map(|(row, given)| (plate.half.0, row * plate.size_against(given)))
            .filter(|one| one.1 < plate.half.1 - 0.1);
        for half in halves.into_iter().chain(one_row) {
            for right in [-1.0, 0.0, 1.0] {
                // with one side where it was, or both moved
                let sized = Plate {
                    half,
                    middle: plate.place(0.0, right * (plate.half.1 - half.1)),
                    ..plate
                };
                out(sized.in_plane_of(&plate));
            }
        }
    }

    /// Changes the sheet `own` to the best way there is. Whether it got better.
    fn improve(&mut self, own: usize, barred: &dyn Fn(usize, &Plate) -> bool) -> bool {
        let Some(had) = self.sheets.get(own).filter(|sheet| !sheet.gone) else {
            return false;
        };
        let before = self.cost(own, Some(had.plate));
        if before < BETTER {
            return false;
        }
        // a sheet that closes an opening is not given up for a line of a few centimetres
        let mut ways = vec![None; usize::from(had.spare && !self.low)];
        self.ways(own, &mut ways);
        let mut better: Vec<(f64, usize, Option<Plate>)> = ways
            .into_par_iter()
            .enumerate()
            .filter(|(_, way)| way.is_none_or(|way| self.allowed(own, &way)))
            .map(|(index, way)| (self.cost(own, way), index, way))
            .filter(|(cost, _, _)| *cost < before - BETTER)
            .collect();
        better.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let best = better
            .into_iter()
            .find(|(_, _, way)| way.is_none_or(|way| !barred(own, &way)));
        let (Some((_, _, way)), Some(sheet)) = (best, self.sheets.get_mut(own)) else {
            return false;
        };
        match way {
            Some(plate) => sheet.plate = plate,
            None => sheet.gone = true,
        }
        true
    }
}

/// The places near each sheet that are wet now: a lattice, and the lines the sheets were laid for.
fn wet_places(scene: &Scene<'_>, own: usize) -> Vec<Wet> {
    let (Some(sheet), Some(near)) = (scene.sheets.get(own), scene.near.get(own)) else {
        return Vec::new();
    };
    if sheet.sizes.is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut read = |at: Pt, line: bool, least: f64| {
        if super::clamp::on_map(at, scene.extent) {
            let ground = scene.base.sample_game(at.0, at.1);
            if scene.water(near, usize::MAX, at, 0.0, None) > ground + least {
                out.push(Wet { at, ground, line });
            }
        }
    };
    let far = sheet.plate.radius() + MOVED_MAX_M;
    let (lo, hi) = (
        (sheet.plate.middle.0 - far, sheet.plate.middle.1 - far),
        (sheet.plate.middle.0 + far, sheet.plate.middle.1 + far),
    );
    let mut x = (lo.0 / WET_STEP_M).ceil() * WET_STEP_M;
    while x <= hi.0 {
        let mut y = (lo.1 / WET_STEP_M).ceil() * WET_STEP_M;
        while y <= hi.1 {
            read((x, y), false, super::super::wet::SEEN_M);
            y += WET_STEP_M;
        }
        x += WET_STEP_M;
    }
    for &index in near {
        let Some((a, b)) = scene.sheets.get(index).and_then(|other| other.span) else {
            continue;
        };
        let length = (b.0 - a.0).hypot(b.1 - a.1);
        let step = 1.0 / length.ceil().clamp(1.0, 100.0);
        let mut share = 0.0;
        while share < 1.0 + step / 2.0 {
            let at = (a.0 + (b.0 - a.0) * share, a.1 + (b.1 - a.1) * share);
            if (at.0 - sheet.plate.middle.0).hypot(at.1 - sheet.plate.middle.1) <= far {
                read(at, true, super::super::wet::SEEN_M);
            }
            share += step;
        }
    }
    out
}

/// Fits `sheets` to each other and to the ground `base`. `barred` says that a sheet, by its place in the list, may not lie so.
pub(super) fn fit(
    base: &Heightmap,
    sheets: Vec<Fitted>,
    barred: &dyn Fn(usize, &Plate) -> bool,
) -> Vec<Fitted> {
    let given = sheets.clone();
    refit(base, &given, (sheets, 0), barred)
}

/// [`fit`] of `sheets` that lie as they were fitted already, but for those from the place `fresh` of the list on. They were
/// `given` otherwise and are moved no further from there.
pub(super) fn refit(
    base: &Heightmap,
    given: &[Fitted],
    (sheets, fresh): (Vec<Fitted>, usize),
    barred: &dyn Fn(usize, &Plate) -> bool,
) -> Vec<Fitted> {
    fit_among(base, given, (sheets, fresh), false, barred)
}

/// The fitted `sheets`, that were `given` otherwise, fitted once more so that the low steps between them go too. That comes
/// last: looked at from the start, the many low steps would keep the few high ones from being mended.
pub(super) fn settle(
    base: &Heightmap,
    given: &[Fitted],
    sheets: Vec<Fitted>,
    barred: &dyn Fn(usize, &Plate) -> bool,
) -> Vec<Fitted> {
    fit_among(base, given, (sheets, 0), true, barred)
}

/// [`refit`], or with `low` [`settle`].
fn fit_among(
    base: &Heightmap,
    given: &[Fitted],
    (sheets, fresh): (Vec<Fitted>, usize),
    low: bool,
    barred: &dyn Fn(usize, &Plate) -> bool,
) -> Vec<Fitted> {
    let count = sheets.len();
    let boxes: Vec<rstar::primitives::GeomWithData<[f64; 2], usize>> = sheets
        .iter()
        .enumerate()
        .filter(|(_, sheet)| sheet.plate.middle.0.is_finite() && sheet.plate.middle.1.is_finite())
        .map(|(index, sheet)| {
            rstar::primitives::GeomWithData::new(
                [sheet.plate.middle.0, sheet.plate.middle.1],
                index,
            )
        })
        .collect();
    let widest = sheets
        .iter()
        .map(|sheet| sheet.plate.radius())
        .filter(|radius| radius.is_finite())
        .fold(0.0, f64::max);
    let tree = rstar::RTree::bulk_load(boxes);
    let mut scene = Scene {
        base,
        extent: f64::from(base.size.saturating_sub(1)) * f64::from(base.cell_m),
        low,
        given: given.iter().map(|sheet| sheet.plate).collect(),
        sheets,
        near: vec![Vec::new(); count],
        wet: vec![Vec::new(); count],
    };
    for index in 0..count {
        let Some(plate) = scene.given.get(index).copied() else {
            continue;
        };
        let reach = plate.radius() + widest + 2.0 * MOVED_MAX_M;
        let mut near: Vec<usize> = tree
            .locate_in_envelope(rstar::AABB::from_corners(
                [plate.middle.0 - reach, plate.middle.1 - reach],
                [plate.middle.0 + reach, plate.middle.1 + reach],
            ))
            .filter(|found| {
                scene.given.get(found.data).is_some_and(|other| {
                    (plate.middle.0 - other.middle.0).hypot(plate.middle.1 - other.middle.1)
                        <= plate.radius() + other.radius() + 2.0 * MOVED_MAX_M
                })
            })
            .map(|found| found.data)
            .collect();
        near.sort_unstable();
        if let Some(slot) = scene.near.get_mut(index) {
            *slot = near;
        }
    }
    scene.wet = (0..count)
        .into_par_iter()
        .map(|index| wet_places(&scene, index))
        .collect();
    // the sheets something has changed beside since they were looked at last: at first those beside a new one
    let mut waiting: Vec<bool> = scene
        .sheets
        .iter()
        .zip(&scene.near)
        .map(|(sheet, near)| sheet.sizes.is_some() && near.iter().any(|&other| other >= fresh))
        .collect();
    for _ in 0..ROUNDS {
        let mut any = false;
        for own in 0..count {
            if !waiting.get_mut(own).is_some_and(std::mem::take) {
                continue;
            }
            if !scene.improve(own, barred) {
                continue;
            }
            any = true;
            for &index in scene.near.get(own).map_or(&[][..], Vec::as_slice) {
                let moves = scene.sheets.get(index).is_some_and(|s| s.sizes.is_some());
                if let Some(slot) = waiting.get_mut(index) {
                    *slot = moves;
                }
            }
        }
        if !any {
            break;
        }
    }
    scene.sheets
}
