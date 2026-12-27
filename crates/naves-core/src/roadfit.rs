// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Fits road pieces to a line: one line in, a sequence of vanilla pieces out.
//!
//! A beam search chooses the arcs and straights that follow the line (each state is the pose after a
//! number of pieces; progress along the line is measured in a window ahead of the last progress, so that a
//! hairpin does not jump across to the other leg). Then, for a line that has to end in a given pose, the
//! lengths of the straight runs are solved so that the end lands on it: with the arcs fixed, the end position is
//! linear in the run lengths.
//!
//! Solvers considered and not used (research section 3.1): MILP and CP-SAT. They want a dependency of
//! hundreds of megabytes for a problem that this search solves per stretch in milliseconds.
//!
//! Coordinates are map metres, headings radians clockwise from north.

use std::cmp::Ordering;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, PoisonError};

use rayon::prelude::*;
use sha2::{Digest, Sha256};

use crate::catalog::{Family, PieceCatalog, PieceKind, Port, RailPart, RoadPiece};

/// Bumped by every change to `fit_line_with` (and what it calls) that changes a result: a [`FitStore`] is only read
/// for the epoch it was written in.
pub const FIT_EPOCH: u32 = 4;
/// Every epoch so far, with the SHA-256 over the golden fits of `crates/naves-core/tests/data/fit_golden.txt` it was
/// made with, oldest first: the last row is [`FIT_EPOCH`] and the hash of the golden file as it is now, so a change to
/// a fit appends a row (`the_fit_epoch_is_bumped_when_fits_change`).
///
/// The table is what tells a store of an older epoch from one of this epoch when the epoch is bumped more than once,
/// and it keeps the hashes of the fits a user's cache folder may still hold. A row is also appended when the golden
/// gains a case and no fit changes: the hash of the golden is the witness, and a row per epoch keeps that readable.
pub const FIT_HISTORY: [(u32, &str); 4] = [
    (
        1,
        "4fb776877d58e851d1e8db496581f7301ecb845a14ec4e5e015df475e9d24371",
    ),
    (
        2,
        "323de8273121426a19185fbac4a4c180d629a6982a433b2e53cecb7c085bfc7c",
    ),
    (
        3,
        "e098b3c99110fd3e75d332a915b24a91fd330920a0736db1b2feaf9ff87cfa1d",
    ),
    (
        4,
        "96dfa7056558c982da4741c762be936954f8764b23437c04b7afc3b946323720",
    ),
];
/// Most pieces a fit read from a [`FitStore`] may have: anything longer is not the fit of a map's road or rail.
pub const MAX_STORED_PIECES: usize = 100_000;

/// A gap this small between the end of the fit and its goal counts as closed.
pub const GAP_CLOSED_M: f64 = 0.10;
/// A gap up to this is tolerated.
pub const GAP_TOLERATED_M: f64 = 0.50;
/// A heading error up to this is tolerated.
pub const KINK_TOLERATED_DEG: f64 = 1.0;

/// How many finished candidates are tried for closing on a fixed end.
const CLOSURE_CANDIDATES: usize = 300;
/// How many states are kept per bucket of progress.
const BEAM_WIDTH: usize = 24;

/// How many states the progress-ordered search keeps per bucket of progress. Over 100 the fits do not get better: the
/// mean largest deviation of 20 lines of 3 km and of 10 of 6 km is the same within the noise of the lines (report of
/// 2026-12-20, fix round 4).
const SWEEP_WIDTH: usize = 150;
/// A line up to this long is searched by the step-ordered beam, whose work grows with the square of the length (3 km of
/// rail 4 s, 3.5 km 5.5 s in release); a longer one by the progress-ordered search, whose work is linear in it.
///
/// Every line of the example map is shorter, so the map is fitted as it was before the second search existed.
const LINEAR_FROM_M: f64 = 3_500.0;

/// A state is dropped when it costs this much more than the best one in its bucket of progress.
const COST_MARGIN: f64 = 12.0;
/// Metres of progress per bucket.
const BUCKET_M: f64 = 5.0;
/// How far ahead of its start the first state looks for the line.
const WINDOW_M: f64 = 60.0;
/// A state is finished when its progress is this close to the end of the line.
const FINISH_M: f64 = 3.0;
/// How many candidates of a line over [`LINEAR_FROM_M`] are closed at once on the threads.
const CLOSURE_BATCH: usize = 16;
/// Minimum frontier size before `search` expands states across `rayon` threads.
const PAR_MIN_STATES: usize = 8;
/// Over the last metres of a road with a fixed end, the heading is pulled towards the goal's. Pulled over 30 m, the
/// row left a bend short of the end to turn towards a heading the line does not have there: 149 pieces over 4 m off on
/// the example map (docs/research/2026-12-25-small-streets.md, "Streets that leave their line").
const ROAD_GOAL_PULL_M: f64 = 10.0;
/// The pull of a road to the deck of a bridge ([`FitRules::road_to_deck`]), and of the second search of a road row that
/// does not meet its fixed end with the short pull: at the port of a junction, or another fixed end, that points far off
/// its road, the last metres alone cannot turn the row (a port 22 degrees off was left turned by 8 degrees).
const ROAD_LONG_PULL_M: f64 = 30.0;
/// The same for a rail: kept at what it was, the repair above was measured on roads only.
const RAIL_GOAL_PULL_M: f64 = 30.0;
/// How far along the line one piece may get, as a multiple of its length: a piece cannot get further than it is long
/// (and some slack). Wider for every row, a row left out the loop or the tip of a hairpin; the wide window is only for a
/// road row that has to end in a port, which pays for passed line ([`ROAD_PROGRESS_FACTOR`])
/// (docs/research/2026-12-25-small-streets.md, "Streets that leave their line").
const PROGRESS_FACTOR: f64 = 1.5;
/// The same for a road row that has to end in a port: such a row can follow a bend that the narrow window loses, and
/// pays for the line it passes over. A row with a free end keeps [`PROGRESS_FACTOR`]: with the wide window it
/// would be finished as soon as it passes near the end of its line, and leave out the bend before it.
const ROAD_PROGRESS_FACTOR: f64 = 3.0;
/// A road piece is taken to pass over line, and pays for it, when it gets further along the line than this many
/// chords of its own and [`PASSING_SLACK_M`].
const PASSING_CHORDS: f64 = 1.3;
/// See [`PASSING_CHORDS`].
const PASSING_SLACK_M: f64 = 2.0;
/// Spacing of the samples of the line that a road piece or row passes over.
const LEFT_OUT_STEP_M: f64 = 4.0;

/// How a search paces itself.
#[derive(Clone, Copy)]
struct Pace {
    /// Over how many metres before a fixed end the heading is pulled to the end's.
    pull_m: f64,
    /// Whether a piece may pass over line and pay for it ([`ROAD_PROGRESS_FACTOR`]).
    passing: bool,
}

/// The distance from `p` to the segment from `a` to `b`.
fn from_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
}

/// How far the line lies from the row of `pieces`, at its farthest sample. Stops at the first sample that is `enough`
/// far: the caller wants no more than that.
fn left_out(pieces: &[FitPiece], line: &Line, enough: f64) -> f64 {
    let Some(first) = pieces.first() else {
        return 0.0;
    };
    let mut points = vec![(first.start.x, first.start.y)];
    points.extend(pieces.iter().map(|p| (p.end.x, p.end.y)));
    let path = Line::new(&points);
    let (total, length) = (line.length(), path.length());
    let mut worst = 0.0_f64;
    let mut at = 0.0;
    while at < total && worst < enough {
        worst = worst.max(path.nearest(line.point_at(at), 0.0, length).distance);
        at += LEFT_OUT_STEP_M;
    }
    worst
}
/// A road row may lie this far from its line before the distance counts against it in the choice among the closed
/// rows.
const ROAD_OFF_LINE_FREE_M: f64 = 4.0;
/// What each metre beyond [`ROAD_OFF_LINE_FREE_M`] adds to the score of a closed road row (a degree of heading error
/// costs 0.2). Without it 1.5 degrees of heading outweighed 28 m of detour (same note). Rails are judged by their own
/// lateral tolerance.
const ROAD_OFF_LINE_COST_PER_M: f64 = 0.2;
/// The shortest straight run that is not nothing.
const MIN_RUN_M: f64 = 6.25;
/// Straight piece lengths, longest first.
const STRAIGHTS: [f64; 3] = [25.0, 12.5, 6.25];
/// Straights shorter than this (or not a number) are not used for rails (the catalog is not filtered).
const MIN_RAIL_STRAIGHT_M: f64 = 0.5;
/// The unit of the table of lengths that straights add up to: a millimetre.
const LATTICE_UNIT_M: f64 = 0.001;
/// The longest length, in metres, that the table of the straights' sums covers; a longer run starts with longest
/// straights until it is inside.
const LATTICE_CAP_M: f64 = 3000.0;
/// How far, in millimetres, the search for a sum of straights goes from the wanted length before it gives up.
const LATTICE_REACH_MM: i64 = 20_000;

/// How a line is fitted: which straights, how much they may overlap and what is good enough.
///
/// Roads keep what they always had ([`FitRules::road`]): straights of 25, 12.5 and 6.25 m, the last piece of a run
/// overlapping the one before it by less than 6.25 m. A rail ([`FitRules::for_family`]) uses the straights of its
/// catalog, closes **exactly without overlap** and judges the result by its own tolerances.
///
/// Rail fits use the track pieces `Straight` and `Arc` only. The `Up` and `Down` pieces of the game are constant-grade
/// ramps; with them a line could not keep the grade change per piece of 0.5 % and they do not join the straights of
/// the standard set at one height, so the fit never uses them: the grade is carried by the straights and curves, which
/// the height solve tilts (rail rules, spec 5.2).
#[derive(Debug, Clone, PartialEq)]
pub struct FitRules {
    /// The straight lengths in metres, longest first. A road takes the pieces of its family nearest to them; a rail
    /// takes exactly these pieces (those of the catalog; one shorter than 0.5 m or not a number is dropped).
    pub straights: Vec<f64>,
    /// The most a straight piece may overlap the one before it, in metres: 6.25 for a road, 0 for a rail (the pieces
    /// join end to end).
    pub max_overlap_m: f64,
    /// The largest distance of a fitted piece from the line that is accepted, in metres. For a road this is the end
    /// gap that [`GAP_TOLERATED_M`] tolerates (the road fit itself does not judge by it); for a rail it is both the
    /// largest deviation and the largest miss of the end (start value 1.0 m, to be measured, spec 5.2).
    pub lateral_tolerance_m: f64,
    /// The end gap that counts as closed, in metres: [`GAP_CLOSED_M`] for a road; for a rail the sum of the straights
    /// of a run is looked for within this of the run's length (start value 0.02 m).
    pub end_closure_m: f64,
    /// For a rail run: how far from its length the sum of its straights may be, in metres, when that takes fewer pieces
    /// (0 for a road and where the end must close: a run is then covered with the sum nearest to it). A stretch in the middle
    /// of a line may end this far off its node: the stretch after it starts where it ends ([`RAIL_SLACK_M`]).
    pub slack_m: f64,
    /// Over how many metres before a fixed end a row's heading is pulled to the end's. A road takes 10 m, and 30 m
    /// to the deck of a bridge ([`FitRules::road_to_deck`]); a rail 30 m.
    pub goal_pull_m: f64,
}

/// The slack ([`FitRules::slack_m`]) of the rails of a stretch in the middle of a line whose next stretch is plain track: it may
/// end up to this far from its node when that takes fewer pieces. Not before a bridge or tunnel, a switch, a node of a crossing
/// and not at the end of a line: those close to [`FitRules::end_closure_m`] (see `roadplace::slack_for`).
pub const RAIL_SLACK_M: f64 = 0.5;

impl FitRules {
    /// The rules roads have always been fitted with.
    #[must_use]
    pub fn road() -> FitRules {
        FitRules {
            straights: STRAIGHTS.to_vec(),
            max_overlap_m: 6.25,
            lateral_tolerance_m: GAP_TOLERATED_M,
            end_closure_m: GAP_CLOSED_M,
            slack_m: 0.0,
            goal_pull_m: ROAD_GOAL_PULL_M,
        }
    }

    /// The rules of a road that ends at the deck of a bridge: [`FitRules::road`] with the long pull. The deck stands
    /// above the ground, so the road before it should turn towards it early and not in its last metres.
    #[must_use]
    pub fn road_to_deck() -> FitRules {
        FitRules {
            goal_pull_m: ROAD_LONG_PULL_M,
            ..FitRules::road()
        }
    }

    /// The rules of `family`: [`FitRules::road`] for a road family; for a rail family the straights of the catalog
    /// (longest first, those shorter than 0.5 m or not finite left out), no overlap, a lateral tolerance of 1.0 m and
    /// a closure of 0.02 m.
    #[must_use]
    pub fn for_family(catalog: &PieceCatalog, family: Family) -> FitRules {
        if !Family::RAILS.contains(&family) {
            return FitRules::road();
        }
        let mut straights: Vec<f64> = catalog
            .straights(family)
            .into_iter()
            .filter(|l| l.is_finite() && *l >= MIN_RAIL_STRAIGHT_M)
            .collect();
        straights.sort_by(|a, b| b.total_cmp(a));
        FitRules {
            straights,
            max_overlap_m: 0.0,
            lateral_tolerance_m: 1.0,
            end_closure_m: 0.02,
            slack_m: 0.0,
            goal_pull_m: RAIL_GOAL_PULL_M,
        }
    }

    /// Whether runs close exactly: the pieces of a run add up to its length, with no overlap.
    fn exact(&self) -> bool {
        self.max_overlap_m <= 0.0
    }
}

/// The straights and curves of a rail family as fit pieces (see [`fit_line_with`]): the models of
/// `catalog.rail(family)` that are [`RailPart::Straight`] or [`RailPart::Arc`] and have two ports. Nothing else is a
/// piece of a fitted line: a turnout is a switch, a grade is not used (see [`FitRules`]).
#[must_use]
pub fn rail_pieces(catalog: &PieceCatalog, family: Family) -> Vec<RoadPiece> {
    let port = |p: &Pose| Port {
        x: p.x,
        z: p.y,
        heading: p.heading,
    };
    catalog
        .rail(family)
        .iter()
        .filter_map(|p| {
            let kind = match p.part {
                RailPart::Straight => PieceKind::Straight,
                RailPart::Arc => PieceKind::Arc,
                _ => return None,
            };
            let [first, last] = p.ports.as_slice() else {
                return None;
            };
            Some(RoadPiece {
                model: p.model.clone(),
                family,
                kind,
                width: 0.0,
                start: port(first),
                end: port(last),
            })
        })
        .collect()
}

/// A position and a direction.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Pose {
    /// East.
    pub x: f64,
    /// North.
    pub y: f64,
    /// Radians clockwise from north.
    pub heading: f64,
}

/// What the end of the fit has to meet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EndGoal {
    /// Nothing: the fit ends where the line ends.
    Free,
    /// A pose that is already fixed (a junction port, a piece already placed).
    Fixed(Pose),
    /// A position: the fit ends on it with any heading. [`StretchFit::gap_m`] is the distance to it.
    Point((f64, f64)),
}

/// One placed piece.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FitPiece {
    /// Model path.
    pub model: String,
    /// Where the model's origin goes, with the rotation of the model.
    pub origin: Pose,
    /// Where the road enters the piece.
    pub start: Pose,
    /// Where the road leaves the piece.
    pub end: Pose,
}

/// The result of a fit.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StretchFit {
    /// The pieces in order; a straight may overlap the one before it.
    pub pieces: Vec<FitPiece>,
    /// Distance between the end of the fit and a fixed goal; 0 for a free end.
    pub gap_m: f64,
    /// Difference between the heading at the end and the goal's; 0 for a free end.
    pub heading_error_deg: f64,
    /// Median distance of the pieces from the line.
    pub median_deviation_m: f64,
    /// Largest distance of the pieces from the line.
    pub max_deviation_m: f64,
}

/// Input that cannot be fitted at all.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FitError {
    /// Fewer than two points.
    #[error("a line needs at least two points")]
    TooFewPoints,
    /// A coordinate is not a number.
    #[error("the line or the poses hold a value that is not a number")]
    NotFinite,
    /// No straight or arc to build with.
    #[error("there are no road pieces to fit with")]
    NoPieces,
}

fn wrap(a: f64) -> f64 {
    let r = a.rem_euclid(TAU);
    if r > PI { r - TAU } else { r }
}

/// Rotates a model vector clockwise by `theta`.
fn rotate(dx: f64, dz: f64, theta: f64) -> (f64, f64) {
    let (s, c) = theta.sin_cos();
    (dx * c + dz * s, -dx * s + dz * c)
}

/// A piece as it may be used: straight, or an arc in one of its two directions.
struct Variant {
    model: String,
    straight: bool,
    /// The port at which the road enters, in model coordinates.
    start: (f64, f64, f64),
    /// Vector from entry to exit in model coordinates.
    delta: (f64, f64),
    turn: f64,
    chord: f64,
}

/// The pieces as variants. With `exact` a straight that is shorter than [`MIN_RAIL_STRAIGHT_M`] or not a number is
/// ignored.
fn variants(pieces: &[RoadPiece], exact: bool) -> Vec<Variant> {
    let mut out = Vec::new();
    for piece in pieces {
        if piece.kind == PieceKind::EndCap {
            continue;
        }
        let straight = piece.kind == PieceKind::Straight;
        if exact && straight && !(piece.chord().is_finite() && piece.chord() >= MIN_RAIL_STRAIGHT_M)
        {
            continue;
        }
        let mut forms = vec![piece.clone()];
        if !straight {
            forms.push(piece.reversed());
        }
        for p in forms {
            out.push(Variant {
                model: p.model.clone(),
                straight,
                start: (p.start.x, p.start.z, p.start.heading),
                delta: (p.end.x - p.start.x, p.end.z - p.start.z),
                turn: p.heading_change(),
                chord: p.chord(),
            });
        }
    }
    out
}

impl Variant {
    /// The pose after placing the variant with its entry at `at`.
    fn end_from(&self, at: Pose) -> Pose {
        let theta = at.heading - self.start.2;
        let (dx, dy) = rotate(self.delta.0, self.delta.1, theta);
        Pose {
            x: at.x + dx,
            y: at.y + dy,
            heading: wrap(at.heading + self.turn),
        }
    }

    fn place(&self, at: Pose) -> FitPiece {
        let theta = at.heading - self.start.2;
        let (ox, oy) = rotate(self.start.0, self.start.1, theta);
        FitPiece {
            model: self.model.clone(),
            origin: Pose {
                x: at.x - ox,
                y: at.y - oy,
                heading: wrap(theta),
            },
            start: at,
            end: self.end_from(at),
        }
    }
}

/// The line with cumulative lengths.
struct Line {
    points: Vec<(f64, f64)>,
    along: Vec<f64>,
    /// The bounding box `[min x, min y, max x, max y]` of each block of [`BLOCK`] segments.
    boxes: Vec<[f64; 4]>,
}

/// Segments per bounding box of [`Line`].
const BLOCK: usize = 16;
/// A block is passed over when its box is this much farther than a distance already found: far more than the
/// rounding of a distance of map coordinates, so that a passed-over block can never hold the nearest point.
const PRUNE_MARGIN_M: f64 = 1e-6;
/// A search over at least this many blocks first looks at the block whose box is nearest to the point.
const SEED_BLOCKS: usize = 8;

/// Where a point is on the line.
struct Near {
    distance: f64,
    s: f64,
    tangent: f64,
}

impl Line {
    fn new(points: &[(f64, f64)]) -> Line {
        let mut along = vec![0.0];
        let mut total = 0.0;
        for pair in points.windows(2) {
            if let [a, b] = pair {
                total += (b.0 - a.0).hypot(b.1 - a.1);
            }
            along.push(total);
        }
        let segments = points.len().saturating_sub(1);
        let boxes = (0..segments.div_ceil(BLOCK))
            .map(|b| {
                let first = b * BLOCK;
                let last = (first + BLOCK).min(segments);
                let mut bounds = [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ];
                for p in points.get(first..=last).unwrap_or_default() {
                    bounds = [
                        bounds[0].min(p.0),
                        bounds[1].min(p.1),
                        bounds[2].max(p.0),
                        bounds[3].max(p.1),
                    ];
                }
                bounds
            })
            .collect();
        Line {
            points: points.to_vec(),
            along,
            boxes,
        }
    }

    fn length(&self) -> f64 {
        self.along.last().copied().unwrap_or(0.0)
    }

    /// The point `station` metres along the line.
    fn point_at(&self, station: f64) -> (f64, f64) {
        let next = self.along.partition_point(|past| *past <= station).max(1);
        match (
            self.points.get(next - 1..=next),
            self.along.get(next - 1..=next),
        ) {
            (Some(&[start, end]), Some(&[from, to])) if to > from => {
                let part = ((station - from) / (to - from)).clamp(0.0, 1.0);
                (
                    start.0 + part * (end.0 - start.0),
                    start.1 + part * (end.1 - start.1),
                )
            }
            _ => self.points.last().copied().unwrap_or_default(),
        }
    }

    /// Squared distance from `point` to the box of `block`: a lower bound of the squared distance to its segments.
    fn box_distance_sq(&self, block: usize, point: (f64, f64)) -> f64 {
        let Some(b) = self.boxes.get(block) else {
            return f64::INFINITY;
        };
        let dx = (b[0] - point.0).max(point.0 - b[2]).max(0.0);
        let dy = (b[1] - point.1).max(point.1 - b[3]).max(0.0);
        dx * dx + dy * dy
    }

    /// Whether the box of `block` is strictly farther than `limit + PRUNE_MARGIN_M` from `point`, avoiding
    /// `hypot` except in the razor-thin `1e-9` boundary band or near float overflow.
    fn block_beyond(&self, block: usize, point: (f64, f64), limit: f64) -> bool {
        if !limit.is_finite() {
            return false;
        }
        let Some(b) = self.boxes.get(block) else {
            return false;
        };
        let dx = (b[0] - point.0).max(point.0 - b[2]).max(0.0);
        let dy = (b[1] - point.1).max(point.1 - b[3]).max(0.0);
        let bound = limit + PRUNE_MARGIN_M;
        if dx > bound || dy > bound {
            return true;
        }
        // `bound^2 <= 1e300 < f64::MAX`, preventing overflow when squaring.
        if bound <= 1e150 {
            let d2 = dx * dx + dy * dy;
            let b2 = bound * bound;
            // `dx*dx + dy*dy` and `bound*bound` round to < 2e-15 relative; `1e-9` leaves a 1e6-ULP margin.
            if d2 > b2 * (1.0 + 1e-9) {
                return true;
            }
            if d2 <= b2 * (1.0 - 1e-9) {
                return false;
            }
        }
        dx.hypot(dy) - PRUNE_MARGIN_M > limit
    }

    /// First segment index whose end arc length is at least `lo`.
    fn first_for(&self, lo: f64) -> usize {
        self.along
            .get(1..)
            .map_or(0, |ends| ends.partition_point(|&s1| s1 < lo))
    }

    /// One past the last segment index whose start arc length is at most `hi`, galloping forward from `first`.
    fn last_from(&self, first: usize, hi: f64) -> usize {
        let segments = self.points.len().saturating_sub(1);
        let Some(starts) = self.along.get(..segments) else {
            return 0;
        };
        let in_window = |&s0: &f64| s0.partial_cmp(&hi) != Some(Ordering::Greater);
        if first >= segments || !starts.get(first).is_some_and(in_window) {
            return starts.partition_point(in_window);
        }
        // Gallop forward from `first`: `expand`'s window is usually only a few segments past `first`.
        let mut step = 1_usize;
        let mut lo = first;
        while let Some(&s0) = lo.checked_add(step).and_then(|idx| starts.get(idx)) {
            if !in_window(&s0) {
                let start = lo + 1;
                let end = lo + step;
                return start
                    + starts
                        .get(start..end)
                        .map_or(0, |s| s.partition_point(in_window));
            }
            lo += step;
            step = step.saturating_mul(2);
        }
        let start = lo + 1;
        start
            + starts
                .get(start..)
                .map_or(0, |s| s.partition_point(in_window))
    }

    /// Upper-bound distance from one nearby block when the window covers many blocks.
    fn seed_distance(
        &self,
        point: (f64, f64),
        window: (f64, f64),
        first: usize,
        last: usize,
    ) -> f64 {
        if last.saturating_sub(first) < SEED_BLOCKS * BLOCK {
            return f64::INFINITY;
        }
        let nearest_block = (first / BLOCK..last.div_ceil(BLOCK))
            .map(|b| (self.box_distance_sq(b, point), b))
            .min_by(|x, y| x.0.total_cmp(&y.0));
        let Some((_, b)) = nearest_block else {
            return f64::INFINITY;
        };
        let s_start = (b * BLOCK).max(first);
        let s_end = ((b + 1) * BLOCK).min(last);
        let (Some(s_along), Some(s_points)) = (
            self.along.get(s_start..=s_end),
            self.points.get(s_start..=s_end),
        ) else {
            return f64::INFINITY;
        };
        let mut seed_d2 = f64::INFINITY;
        let mut seed_ex_ey = (0.0_f64, 0.0_f64);
        let mut seed = f64::INFINITY;
        for (s_pair, p_pair) in s_along.windows(2).zip(s_points.windows(2)) {
            let ([s0, s1], [from, to]) = (s_pair, p_pair) else {
                continue;
            };
            if let Some((_, ex, ey, d2)) =
                segment_nearest(point, window, [*s0, *s1], [*from, *to], f64::INFINITY)
            {
                // Keep squared distances inside `[1e-200, 1e200]` to stay clear of subnormal underflow and `f64::MAX`.
                if (1e-200..=1e200).contains(&d2) {
                    if d2 < seed_d2 {
                        seed_d2 = d2;
                        seed_ex_ey = (ex, ey);
                    }
                } else {
                    seed = seed.min(ex.hypot(ey));
                }
            }
        }
        if seed_d2 <= 1e200 {
            seed = seed.min(seed_ex_ey.0.hypot(seed_ex_ey.1));
        }
        seed
    }

    /// The direction of segment `i`, as a heading.
    fn tangent(&self, i: usize) -> f64 {
        match (self.points.get(i), self.points.get(i + 1)) {
            (Some(from), Some(to)) => (to.0 - from.0).atan2(to.1 - from.1),
            _ => 0.0,
        }
    }

    /// The nearest point of the line among those whose arc length lies in `[lo, hi]`; of equal ones, the first.
    ///
    /// Looks only at the segments of the window (the arc lengths never decrease along the line) and passes
    /// over blocks of segments whose box is farther than a distance already found. Block pruning relies on
    /// [`PRUNE_MARGIN_M`] (`1e-6 m`) absorbing segment-projection rounding, which holds bit-for-bit across
    /// map-scale coordinates (`|x|, |y| <= ~1e8 m`; above `~1e9 m`, ULP rounding exceeds `1e-6 m`).
    ///
    /// Crate considered for the pruning: `rstar` (an R*-tree, 0.14.0, MIT or Apache-2.0, maintained by the georust
    /// group, many users). Not used: the query here is the nearest point of one polyline within a window of arc
    /// length that the segments' order already gives by binary search, the line is built once per placed part and
    /// searched about a hundred thousand times per piece, so a tree per line would be built for few queries, and the
    /// result must be bit for bit the old linear scan's (the first of equal distances, the same arithmetic per
    /// segment), which a tree's traversal order does not promise. 16 segments per box and a seed block are
    /// enough for the speed that is needed.
    fn nearest(&self, point: (f64, f64), lo: f64, hi: f64) -> Near {
        if lo.is_nan() || hi.is_nan() || lo > hi {
            return Near {
                distance: f64::INFINITY,
                s: lo,
                tangent: 0.0,
            };
        }
        let first = self.first_for(lo);
        let last = self.last_from(first, hi);
        self.nearest_in(point, lo, hi, first, last)
    }

    /// [`Line::nearest`] when the caller already knows the segment window `first..last` for `[lo, hi]`.
    fn nearest_in(&self, point: (f64, f64), lo: f64, hi: f64, first: usize, last: usize) -> Near {
        let mut best = NearestBest::new(lo);
        // a window that is empty or has a NaN end holds nothing (and `clamp` below panics on it)
        if lo.is_nan() || hi.is_nan() || lo > hi || first >= last {
            return best.finish(self);
        }
        let (Some(along), Some(points)) = (self.along.get(..=last), self.points.get(..=last))
        else {
            return best.finish(self);
        };
        let seed = self.seed_distance(point, (lo, hi), first, last);
        // For `|point| <= 1e7`, `from + along * (to - from)` (`0 <= along <= 1`) lies at most ~2 ULPs
        // (`~2e-9 m`) outside `[min(from, to), max(from, to)]`, so `bx^2 + by^2` exceeds `ex^2 + ey^2`
        // by at most `4e-9 * d + 4e-18`, which `1e-8 * d2 + 1e-6` (`box_cutoff_d2`) absorbs for every `d`.
        let use_box_reject = point.0.abs() <= 1e7 && point.1.abs() <= 1e7;

        let mut i = first;
        'blocks: while i < last {
            let block = i / BLOCK;
            let end = ((block + 1) * BLOCK).min(last);
            if let Some(limit) = best.block_limit(seed)
                && self.block_beyond(block, point, limit)
            {
                i = end;
                continue;
            }
            let (Some(b_along), Some(b_points)) = (along.get(i..=end), points.get(i..=end)) else {
                break;
            };
            let seg_box_cutoff = if use_box_reject {
                best.box_cutoff_d2
            } else {
                f64::INFINITY
            };
            for (k, (s_pair, p_pair)) in b_along.windows(2).zip(b_points.windows(2)).enumerate() {
                let ([s0, s1], [from, to]) = (s_pair, p_pair) else {
                    continue;
                };
                if let Some((s, ex, ey, d2)) =
                    segment_nearest(point, (lo, hi), [*s0, *s1], [*from, *to], seg_box_cutoff)
                    && best.consider(i + k, s, ex, ey, d2)
                {
                    break 'blocks;
                }
            }
            i = end;
        }
        best.finish(self)
    }

    /// Plain scan of every segment in `[lo, hi]`, kept as a test oracle for [`Line::nearest`].
    #[cfg(test)]
    fn nearest_reference(&self, point: (f64, f64), lo: f64, hi: f64) -> Near {
        let mut best = Near {
            distance: f64::INFINITY,
            s: lo,
            tangent: 0.0,
        };
        if lo.is_nan() || hi.is_nan() || lo > hi {
            return best;
        }
        for (i, pair) in self.points.windows(2).enumerate() {
            let (Some(&s0), Some(&s1)) = (self.along.get(i), self.along.get(i + 1)) else {
                continue;
            };
            if s1 < lo || s0 > hi {
                continue;
            }
            let [from, to] = pair else { continue };
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let len2 = dx * dx + dy * dy;
            let along = if len2 > 0.0 {
                (((point.0 - from.0) * dx + (point.1 - from.1) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let s = (s0 + along * (s1 - s0)).clamp(lo, hi);
            let along = if s1 > s0 { (s - s0) / (s1 - s0) } else { 0.0 };
            let q = (from.0 + along * dx, from.1 + along * dy);
            let distance = (point.0 - q.0).hypot(point.1 - q.1);
            if distance < best.distance {
                best = Near {
                    distance,
                    s,
                    tangent: dx.atan2(dy),
                };
            }
        }
        best
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(test, derive(Debug))]
struct State {
    /// The last move in the arena, or `u32::MAX` for the start.
    node: u32,
    pose: Pose,
    s: f64,
    cost: f64,
}

#[cfg_attr(test, derive(Clone))]
struct Candidate {
    state: State,
    parent: u32,
    variant: u16,
    bucket: i64,
    key: (i64, i64, i64, i64),
}

fn bucket_of(s: f64) -> i64 {
    // progress is never negative
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a floor of a small positive number"
    )]
    let b = (s / BUCKET_M).floor() as i64;
    b
}

fn quantised(v: f64, step: f64) -> i64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a rounded pose component, far inside i64"
    )]
    let q = (v / step).round() as i64;
    q
}

/// The sequence of variants (indices) from the search, and its cost.
struct Found {
    moves: Vec<u16>,
    cost: f64,
}

/// Tracks the running best segment in [`Line::nearest_in`] while deferring `hypot` and `atan2`.
struct NearestBest {
    j: Option<usize>,
    s: f64,
    d2: f64,
    ex_ey: (f64, f64),
    dist: Option<f64>,
    cutoff_upper: f64,
    cutoff_lower: f64,
    box_cutoff_d2: f64,
}

impl NearestBest {
    fn new(lo: f64) -> Self {
        Self {
            j: None,
            s: lo,
            d2: f64::INFINITY,
            ex_ey: (0.0, 0.0),
            dist: None,
            cutoff_upper: f64::INFINITY,
            cutoff_lower: f64::INFINITY,
            box_cutoff_d2: f64::INFINITY,
        }
    }

    #[inline]
    fn block_limit(&self, seed: f64) -> Option<f64> {
        if self.j.is_none() && !seed.is_finite() {
            return None;
        }
        let best_upper = match self.dist {
            Some(d) => d,
            // `d2` is in `[1e-200, 1e200]` (`<= 1e200` avoids overflow), and `sqrt` rounds by at most
            // 0.5 ULP (~`1e-16`), so `*(1 + 1e-12)` is a strict upper bound on `ex.hypot(ey)`.
            None if self.d2 <= 1e200 => self.d2.sqrt() * (1.0 + 1e-12),
            _ => f64::INFINITY,
        };
        Some(best_upper.min(seed))
    }

    /// Updates `self` if `(ex, ey)` is strictly closer; returns `true` when distance reaches zero.
    #[inline]
    fn consider(&mut self, j: usize, s: f64, ex: f64, ey: f64, d2: f64) -> bool {
        // Keep `d2` inside `[1e-200, 1e200]`: safely above subnormal underflow (~`1e-308`) where `d2`
        // can flush to zero for non-zero `(ex, ey)`, and safely below `f64::MAX` overflow (~`1.8e308`).
        if (1e-200..=1e200).contains(&d2)
            && (self.j.is_none() || (1e-200..=1e200).contains(&self.d2))
        {
            if d2 > self.cutoff_upper {
                return false;
            }
            if d2 < self.cutoff_lower {
                self.set(j, s, ex, ey, d2, None);
                return false;
            }
        }
        let cur_best = match self.j {
            None => f64::INFINITY,
            Some(_) => *self
                .dist
                .get_or_insert_with(|| self.ex_ey.0.hypot(self.ex_ey.1)),
        };
        let distance = ex.hypot(ey);
        if distance < cur_best {
            self.set(j, s, ex, ey, d2, Some(distance));
            return distance <= 0.0;
        }
        false
    }

    #[inline]
    fn set(&mut self, j: usize, s: f64, ex: f64, ey: f64, d2: f64, dist: Option<f64>) {
        self.j = Some(j);
        self.s = s;
        self.d2 = d2;
        self.ex_ey = (ex, ey);
        self.dist = dist;
        // `ex*ex + ey*ey` and `hypot` differ by at most ~`2e-15` relative, so outside the `1e-8` band
        // the order of `d2` strictly matches `hypot`. `+ 1e-6` gives `>= 1 mm^2` absolute slack for small `d`.
        self.cutoff_upper = d2 * (1.0 + 1e-8);
        self.cutoff_lower = d2 * (1.0 - 1e-8);
        self.box_cutoff_d2 = self.cutoff_upper + 1e-6;
    }

    fn finish(&self, line: &Line) -> Near {
        if let Some(j) = self.j {
            let distance = self
                .dist
                .unwrap_or_else(|| self.ex_ey.0.hypot(self.ex_ey.1));
            Near {
                distance,
                s: self.s,
                tangent: line.tangent(j),
            }
        } else {
            Near {
                distance: f64::INFINITY,
                s: self.s,
                tangent: 0.0,
            }
        }
    }
}

/// Projects `point` onto segment `pts` clamped to `window`, returning `(s, ex, ey, d2)` unless
/// outside `window` or its bounding box exceeds `box_cutoff_d2`.
#[inline]
fn segment_nearest(
    point: (f64, f64),
    window: (f64, f64),
    stations: [f64; 2],
    pts: [(f64, f64); 2],
    box_cutoff_d2: f64,
) -> Option<(f64, f64, f64, f64)> {
    let [s0, s1] = stations;
    let (lo, hi) = window;
    if s1 < lo || s0 > hi {
        return None;
    }
    let [from, to] = pts;
    // `f64::INFINITY` disables pre-reject; finite values are `<= 1e200 * (1 + 1e-8) + 1e-6 < f64::MAX`.
    if box_cutoff_d2 <= 1e200 {
        let bx = (from.0.min(to.0) - point.0)
            .max(point.0 - from.0.max(to.0))
            .max(0.0);
        let by = (from.1.min(to.1) - point.1)
            .max(point.1 - from.1.max(to.1))
            .max(0.0);
        if bx * bx + by * by > box_cutoff_d2 {
            return None;
        }
    }
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let len2 = dx * dx + dy * dy;
    let along = if len2 > 0.0 {
        (((point.0 - from.0) * dx + (point.1 - from.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    // keep to the window
    let s = (s0 + along * (s1 - s0)).clamp(lo, hi);
    let along = if s1 > s0 { (s - s0) / (s1 - s0) } else { 0.0 };
    let q = (from.0 + along * dx, from.1 + along * dy);
    let (ex, ey) = (point.0 - q.0, point.1 - q.1);
    Some((s, ex, ey, ex * ex + ey * ey))
}

/// The states one piece further from `state`, for every variant.
fn expand(
    state: &State,
    line: &Line,
    goal: Option<Pose>,
    vars: &[Variant],
    pace: Pace,
    out: &mut Vec<Candidate>,
) {
    let total = line.length();
    let from = (state.s - 1.0).max(0.0);
    let first = if from.is_nan() {
        0
    } else {
        line.first_for(from)
    };
    let mut prev_reach = f64::NAN;
    let mut prev_last = 0_usize;
    for (index, v) in vars.iter().enumerate() {
        let end = v.end_from(state.pose);
        // a piece cannot get further along the line than its own length (and some slack)
        let factor = if pace.passing {
            ROAD_PROGRESS_FACTOR
        } else {
            PROGRESS_FACTOR
        };
        let reach = (state.s + v.chord * factor + 5.0).min(total);
        let last = if reach.to_bits() == prev_reach.to_bits() {
            prev_last
        } else if from.is_nan() || reach.is_nan() || from > reach {
            0
        } else {
            let l = line.last_from(first, reach);
            prev_reach = reach;
            prev_last = l;
            l
        };
        let near = line.nearest_in((end.x, end.y), from, reach, first, last);
        let s = state.s.max(near.s);
        if s < state.s + 0.05 && s < total - FINISH_M {
            continue;
        }
        let mid = line.nearest_in(
            (
                f64::midpoint(state.pose.x, end.x),
                f64::midpoint(state.pose.y, end.y),
            ),
            from,
            reach,
            first,
            last,
        );
        let dh = wrap(end.heading - near.tangent);
        // towards the end of a line that has to meet a pose, the heading is pulled to the pose's
        let pull = goal.map_or(0.0, |g| {
            let weight = ((s - (total - pace.pull_m)) / pace.pull_m).clamp(0.0, 1.0);
            weight * 100.0 * wrap(end.heading - g.heading).powi(2)
        });
        let lateral = f64::midpoint(mid.distance.powi(2), near.distance.powi(2));
        // a piece that gets further than its length pays for the line it passes over
        let mut passed = 0.0;
        if pace.passing && s - state.s > v.chord * PASSING_CHORDS + PASSING_SLACK_M {
            let mut at = state.s + LEFT_OUT_STEP_M / 2.0;
            while at < s {
                let far = from_segment(
                    line.point_at(at),
                    (state.pose.x, state.pose.y),
                    (end.x, end.y),
                );
                passed += LEFT_OUT_STEP_M * (far - ROAD_OFF_LINE_FREE_M).max(0.0).powi(2);
                at += LEFT_OUT_STEP_M;
            }
        }
        let cost = state.cost
            + v.chord * (pull + lateral + 100.0 * dh * dh)
            + passed
            + 5.0
            + 20.0 * v.turn.abs();
        let Ok(variant) = u16::try_from(index) else {
            continue;
        };
        out.push(Candidate {
            state: State {
                node: 0,
                pose: end,
                s,
                cost,
            },
            parent: state.node,
            variant,
            bucket: bucket_of(s),
            key: (
                bucket_of(s),
                quantised(end.x, 0.5),
                quantised(end.y, 0.5),
                quantised(end.heading.to_degrees(), 1.0),
            ),
        });
    }
}

/// The cheapest ways to lay pieces along `line`, the cheapest first.
///
/// A line up to [`LINEAR_FROM_M`] is searched by [`search_beam`], which keeps the fits of the map as they were and costs
/// the square of the length; a longer one by [`search_sweep`], whose work is linear in it, so that a line of any length
/// the caller hands over costs seconds and not minutes.
fn search(
    line: &Line,
    start: Pose,
    goal: Option<Pose>,
    vars: &[Variant],
    pace: Pace,
) -> Vec<Found> {
    if line.length() <= LINEAR_FROM_M {
        search_beam(line, start, goal, vars, pace)
    } else {
        let swept = search_sweep(line, start, goal, vars, pace);
        tracing::debug!(
            states = swept.states,
            length_m = line.length(),
            "swept a long line"
        );
        swept.found
    }
}

/// The cheapest candidates of the step-ordered beam search over `line`, the cheapest first: the search of a line up to
/// [`LINEAR_FROM_M`] (see [`search`]).
///
/// Every state of the frontier is expanded at every step and none is dropped for the progress it has made, so the work
/// of a search is its states times its steps — about `L / 2` steps at `BEAM_WIDTH` states per bucket of progress, and
/// the frontier covers more of the line the longer the line is (four times the work for twice the line, measured
/// 2026-12-19 on the golden's generator: 3 km of rail 4.3 M states, 6 km 16.5 M, 12 km 65.7 M).
///
/// A search ordered by *step* is what makes it grow: every state lays one piece per step, so the states that lay long
/// pieces pull ahead of those that lay short ones and the frontier spreads over the line. Bounding that spread costs
/// the fit — a window of 2 000 m behind the leader made every rail fit of 6 km and more stray two to three times as
/// far, and holding the leaders back changed 8 of the golden's 200 cases — because the spread is a property of the
/// beam's *extreme* states (the sprinter that is alone in its bucket, the straggler near the start), not of the state
/// the fit ends up best with.
///
/// A search ordered by progress has no such spread: it is [`search_sweep`], which fits the longer lines.
fn search_beam(
    line: &Line,
    start: Pose,
    goal: Option<Pose>,
    vars: &[Variant],
    pace: Pace,
) -> Vec<Found> {
    let _search_span = tracing::debug_span!("fn.roadfit.beam_search").entered();
    let total = line.length();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a piece count guard from a length"
    )]
    let guard = (total / 2.0) as usize + 16;
    let mut arena: Vec<(u32, u16)> = Vec::new();
    let first = line.nearest((start.x, start.y), 0.0, WINDOW_M);
    let root = State {
        node: u32::MAX,
        pose: start,
        s: first.s,
        cost: 0.0,
    };
    let mut frontier = vec![root];
    let mut done: Vec<(State, f64)> = Vec::new();
    let mut best_partial = root;
    for _ in 0..guard {
        if frontier.is_empty() {
            break;
        }
        let _step_span = tracing::debug_span!("fn.roadfit.beam_step").entered();
        let candidates = step_candidates(&frontier, line, goal, vars, pace);
        let _prune_span = tracing::debug_span!("fn.roadfit.beam_prune").entered();
        prune(
            candidates,
            total,
            &mut arena,
            &mut frontier,
            &mut done,
            &mut best_partial,
        );
    }
    finish_search(&arena, done, best_partial)
}

/// The ways the search found: the states that reached the end of the line, the cheapest first, and the furthest state
/// if none of them did.
fn finish_search(
    arena: &[(u32, u16)],
    mut done: Vec<(State, f64)>,
    best_partial: State,
) -> Vec<Found> {
    let rebuild = |state: &State| {
        let mut moves = Vec::new();
        let mut node = state.node;
        while let Some(&(parent, variant)) = arena.get(usize::try_from(node).unwrap_or(usize::MAX))
        {
            moves.push(variant);
            node = parent;
        }
        moves.reverse();
        moves
    };
    if done.is_empty() {
        return vec![Found {
            moves: rebuild(&best_partial),
            cost: best_partial.cost,
        }];
    }
    done.sort_by(|x, y| x.1.total_cmp(&y.1).then(x.0.node.cmp(&y.0.node)));
    done.iter()
        .take(CLOSURE_CANDIDATES)
        .map(|(state, cost)| Found {
            moves: rebuild(state),
            cost: *cost,
        })
        .collect()
}

/// What [`search_sweep`] found, and how many states it kept to find it.
struct Swept {
    found: Vec<Found>,
    /// The states that were kept and expanded (not those that reached the end): at most [`SWEEP_WIDTH`] for each bucket of progress of the line.
    states: usize,
}

/// The progress-ordered search over `line`: the buckets of progress ([`BUCKET_M`]) are worked in ascending order, one
/// at a time. A candidate waits in the bucket of its own progress; when its turn comes the bucket keeps its cheapest
/// [`SWEEP_WIDTH`] candidates that share no pose with a cheaper one in it, and the pieces laid on them wait in the
/// buckets after it. A candidate whose progress is in a bucket that is worked already waits in the next one.
///
/// Every state that reaches a bucket competes there, however many pieces it took to get there. That is what the beam of
/// [`search_beam`] cannot do: it lets every state lay one piece per step, so the states that lay long pieces pull
/// ahead of those that lay short ones and the frontier spreads over more of the line the longer it is. Here there are
/// no steps, so the work is at most [`SWEEP_WIDTH`] states per bucket: linear in the length of the line, and there is
/// no cap of any kind. There is no cost margin either: a band around the bucket's own best starves a long line (the
/// cheapest states of a bucket are the ones that crawl, and the frontier collapses to one of them).
fn search_sweep(
    line: &Line,
    start: Pose,
    goal: Option<Pose>,
    vars: &[Variant],
    pace: Pace,
) -> Swept {
    let _search_span = tracing::debug_span!("fn.roadfit.sweep_search").entered();
    let root = State {
        node: u32::MAX,
        pose: start,
        s: line.nearest((start.x, start.y), 0.0, WINDOW_M).s,
        cost: 0.0,
    };
    let mut sweep = Sweep {
        total: line.length(),
        arena: Vec::new(),
        done: Vec::new(),
        best_partial: root,
        waiting: BTreeMap::new(),
    };
    for candidate in step_candidates(&[root], line, goal, vars, pace) {
        sweep.file(candidate, -1);
    }
    while let Some((bucket, batch)) = sweep.waiting.pop_first() {
        let states = sweep.keep(batch);
        for candidate in step_candidates(&states, line, goal, vars, pace) {
            sweep.file(candidate, bucket);
        }
    }
    Swept {
        states: sweep.arena.len().saturating_sub(sweep.done.len()),
        found: finish_search(&sweep.arena, sweep.done, sweep.best_partial),
    }
}

/// The state of one [`search_sweep`].
struct Sweep {
    /// The length of the line.
    total: f64,
    /// The last move of every state that was kept, by node: the node of its parent and the variant it laid.
    arena: Vec<(u32, u16)>,
    /// The states that reached the end of the line, with the cost they reached it at.
    done: Vec<(State, f64)>,
    /// The state that came furthest, for a line that nothing reaches the end of.
    best_partial: State,
    /// The candidates of the buckets that are not worked yet.
    waiting: BTreeMap<i64, Vec<Candidate>>,
}

impl Sweep {
    /// Files a candidate: as a state that reached the end of the line, or in the bucket of its progress. A candidate
    /// whose progress is in the bucket being worked (`worked`, `-1` before the first) waits in the next one, and one
    /// whose progress is behind it is dropped, so a bucket's index is at most one more than its states' progress.
    fn file(&mut self, mut candidate: Candidate, worked: i64) {
        if candidate.state.s >= self.total - FINISH_M {
            let Ok(node) = u32::try_from(self.arena.len()) else {
                return;
            };
            self.arena.push((candidate.parent, candidate.variant));
            let state = State {
                node,
                ..candidate.state
            };
            self.note(state);
            self.done.push((state, state.cost));
            return;
        }
        if candidate.bucket < worked {
            // behind the bucket that is being worked: the child of a state that was moved on, creeping less than a
            // bucket per piece. Moving it on too would let the index run ahead of the progress by a bucket a piece.
            return;
        }
        candidate.bucket = candidate.bucket.max(worked.saturating_add(1));
        candidate.key.0 = candidate.bucket;
        self.waiting
            .entry(candidate.bucket)
            .or_default()
            .push(candidate);
    }

    /// Remembers the state that came furthest along the line, or the cheaper of two that came as far.
    fn note(&mut self, state: State) {
        if state.s > self.best_partial.s
            || (state.s >= self.best_partial.s && state.cost < self.best_partial.cost)
        {
            self.best_partial = state;
        }
    }

    /// The states a bucket keeps: its cheapest [`SWEEP_WIDTH`] candidates that share no pose with a cheaper one in it.
    fn keep(&mut self, mut batch: Vec<Candidate>) -> Vec<State> {
        let _span = tracing::debug_span!("fn.roadfit.sweep_keep").entered();
        batch.sort_unstable_by(|x, y| {
            x.state
                .cost
                .total_cmp(&y.state.cost)
                .then(x.parent.cmp(&y.parent))
                .then(x.variant.cmp(&y.variant))
        });
        let mut seen: BTreeSet<(i64, i64, i64, i64)> = BTreeSet::new();
        batch.retain(|c| seen.insert(c.key));
        batch.truncate(SWEEP_WIDTH);
        let mut states: Vec<State> = Vec::with_capacity(batch.len());
        for c in batch {
            let Ok(node) = u32::try_from(self.arena.len()) else {
                continue;
            };
            self.arena.push((c.parent, c.variant));
            let state = State { node, ..c.state };
            self.note(state);
            states.push(state);
        }
        states
    }
}

/// The candidates of one step: a piece laid on each state of the frontier.
fn step_candidates(
    frontier: &[State],
    line: &Line,
    goal: Option<Pose>,
    vars: &[Variant],
    pace: Pace,
) -> Vec<Candidate> {
    let _span = tracing::debug_span!("fn.roadfit.candidates").entered();
    let mut candidates: Vec<Candidate> = Vec::new();
    if frontier.len() >= PAR_MIN_STATES {
        let batches: Vec<Vec<Candidate>> = frontier
            .par_iter()
            .map(|state| {
                let mut out = Vec::with_capacity(vars.len());
                expand(state, line, goal, vars, pace, &mut out);
                out
            })
            .collect();
        let total_len: usize = batches.iter().map(Vec::len).sum();
        candidates.reserve(total_len);
        for mut batch in batches {
            candidates.append(&mut batch);
        }
    } else {
        for state in frontier {
            expand(state, line, goal, vars, pace, &mut candidates);
        }
    }
    candidates
}

/// Drops candidates above their bucket's best cost plus [`COST_MARGIN`] before sorting, unless any cost is `NaN`.
fn drop_above_margin(candidates: &mut Vec<Candidate>) {
    if candidates.is_empty() {
        return;
    }
    let mut min_b = i64::MAX;
    let mut max_b = i64::MIN;
    for c in candidates.iter() {
        if c.state.cost.is_nan() {
            return;
        }
        min_b = min_b.min(c.bucket);
        max_b = max_b.max(c.bucket);
    }
    let span = max_b
        .checked_sub(min_b)
        .and_then(|d| usize::try_from(d).ok())
        .and_then(|d| d.checked_add(1));
    let mut stack = [f64::INFINITY; 128];
    let mut heap = Vec::new();
    if let Some(span) = span
        && span <= 4096
        && let Some(mins) = if span <= stack.len() {
            stack.get_mut(..span)
        } else {
            heap.resize(span, f64::INFINITY);
            Some(heap.as_mut_slice())
        }
    {
        for c in candidates.iter() {
            let Some(idx) = c
                .bucket
                .checked_sub(min_b)
                .and_then(|d| usize::try_from(d).ok())
            else {
                continue;
            };
            if let Some(slot) = mins.get_mut(idx)
                && c.state.cost.total_cmp(slot).is_lt()
            {
                *slot = c.state.cost;
            }
        }
        candidates.retain(|c| {
            c.bucket
                .checked_sub(min_b)
                .and_then(|d| usize::try_from(d).ok())
                .and_then(|idx| mins.get(idx))
                .is_none_or(|best| c.state.cost <= *best + COST_MARGIN)
        });
        return;
    }

    let mut min_cost: BTreeMap<i64, f64> = BTreeMap::new();
    for c in candidates.iter() {
        min_cost
            .entry(c.bucket)
            .and_modify(|m| {
                if c.state.cost.total_cmp(m).is_lt() {
                    *m = c.state.cost;
                }
            })
            .or_insert(c.state.cost);
    }
    candidates.retain(|c| {
        min_cost
            .get(&c.bucket)
            .is_none_or(|best| c.state.cost <= *best + COST_MARGIN)
    });
}

/// Keeps up to [`BEAM_WIDTH`] deduplicated candidates per bucket within [`COST_MARGIN`] of the bucket's best.
///
/// Drops candidates above `best + COST_MARGIN` before sorting (unless a cost is `NaN`, in which case `NaN > x` is
/// false and a dropped candidate could still block a `NaN` candidate with the same key in `seen`, which the old
/// sort-then-dedup step would have kept).
fn prune(
    mut candidates: Vec<Candidate>,
    total: f64,
    arena: &mut Vec<(u32, u16)>,
    frontier: &mut Vec<State>,
    done: &mut Vec<(State, f64)>,
    best_partial: &mut State,
) {
    drop_above_margin(&mut candidates);
    candidates.sort_unstable_by(|x, y| {
        x.state
            .cost
            .total_cmp(&y.state.cost)
            .then(x.parent.cmp(&y.parent))
            .then(x.variant.cmp(&y.variant))
    });
    let mut seen: BTreeSet<(i64, i64, i64, i64)> = BTreeSet::new();
    let mut per_bucket: BTreeMap<i64, (usize, f64)> = BTreeMap::new();
    frontier.clear();
    for c in candidates {
        if !seen.insert(c.key) {
            continue;
        }
        let (kept, best) = per_bucket.entry(c.bucket).or_insert((0, c.state.cost));
        if *kept >= BEAM_WIDTH || c.state.cost > *best + COST_MARGIN {
            continue;
        }
        *kept += 1;
        let Ok(node) = u32::try_from(arena.len()) else {
            continue;
        };
        arena.push((c.parent, c.variant));
        let state = State { node, ..c.state };
        if state.s > best_partial.s || (state.s >= best_partial.s && state.cost < best_partial.cost)
        {
            *best_partial = state;
        }
        if state.s >= total - FINISH_M {
            done.push((state, state.cost));
        } else {
            frontier.push(state);
        }
    }
}

/// The beam prune as it was before the pre-sort drop, kept as a test oracle for [`prune`].
#[cfg(test)]
fn prune_reference(
    mut candidates: Vec<Candidate>,
    total: f64,
    arena: &mut Vec<(u32, u16)>,
    frontier: &mut Vec<State>,
    done: &mut Vec<(State, f64)>,
    best_partial: &mut State,
) {
    candidates.sort_by(|x, y| {
        x.state
            .cost
            .total_cmp(&y.state.cost)
            .then(x.parent.cmp(&y.parent))
            .then(x.variant.cmp(&y.variant))
    });
    let mut seen: BTreeSet<(i64, i64, i64, i64)> = BTreeSet::new();
    let mut per_bucket: BTreeMap<i64, (usize, f64)> = BTreeMap::new();
    frontier.clear();
    for c in candidates {
        if !seen.insert(c.key) {
            continue;
        }
        let (kept, best) = per_bucket.entry(c.bucket).or_insert((0, c.state.cost));
        if *kept >= BEAM_WIDTH || c.state.cost > *best + COST_MARGIN {
            continue;
        }
        *kept += 1;
        let Ok(node) = u32::try_from(arena.len()) else {
            continue;
        };
        arena.push((c.parent, c.variant));
        let state = State { node, ..c.state };
        if state.s > best_partial.s || (state.s >= best_partial.s && state.cost < best_partial.cost)
        {
            *best_partial = state;
        }
        if state.s >= total - FINISH_M {
            done.push((state, state.cost));
        } else {
            frontier.push(state);
        }
    }
}

/// An arc, or a straight run of a length.
enum Element {
    Arc(u16),
    /// A straight run of a length that is still to be covered.
    Run(f64),
    /// A straight run covered by these straights (indices into the straight set, in order), end to end; the length is
    /// the sum of theirs.
    Planned(Vec<usize>, f64),
}

fn elements(found: &Found, vars: &[Variant]) -> Vec<Element> {
    let mut out: Vec<Element> = Vec::new();
    for &m in &found.moves {
        let Some(v) = vars.get(usize::from(m)) else {
            continue;
        };
        if v.straight {
            match out.last_mut() {
                Some(Element::Run(l)) => *l += v.chord,
                _ => out.push(Element::Run(v.chord)),
            }
        } else {
            out.push(Element::Arc(m));
        }
    }
    out
}

/// The pose at the start of each element and at the end, with the run lengths as they are.
fn walk(start: Pose, elems: &[Element], vars: &[Variant]) -> (Vec<Pose>, Pose) {
    let mut at = start;
    let mut starts = Vec::new();
    for e in elems {
        starts.push(at);
        match e {
            Element::Arc(i) => {
                if let Some(v) = vars.get(usize::from(*i)) {
                    at = v.end_from(at);
                }
            }
            Element::Run(l) | Element::Planned(_, l) => {
                at = Pose {
                    x: at.x + l * at.heading.sin(),
                    y: at.y + l * at.heading.cos(),
                    heading: at.heading,
                };
            }
        }
    }
    (starts, at)
}

/// Changes the lengths of the straight runs as little as possible so that the end lands on `goal`;
/// a run is either nothing or at least `min_run` (a run that is `Planned` is not changed).
fn close(start: Pose, elems: &mut [Element], vars: &[Variant], goal: (f64, f64), min_run: f64) {
    for _ in 0..8 {
        let (starts, end) = walk(start, elems, vars);
        let want = (goal.0 - end.x, goal.1 - end.y);
        if want.0.hypot(want.1) < 1e-9 {
            return;
        }
        // directions of the runs that may still change
        let mut free: Vec<(usize, (f64, f64))> = Vec::new();
        for (i, (e, s)) in elems.iter().zip(&starts).enumerate() {
            if let Element::Run(_) = e {
                free.push((i, (s.heading.sin(), s.heading.cos())));
            }
        }
        let Some(delta) = min_norm(&free.iter().map(|f| f.1).collect::<Vec<_>>(), want) else {
            return;
        };
        let mut clipped = false;
        for ((i, _), d) in free.iter().zip(delta) {
            if let Some(Element::Run(l)) = elems.get_mut(*i) {
                let wanted = *l + d;
                let allowed = if wanted < min_run / 2.0 {
                    0.0
                } else {
                    wanted.max(min_run)
                };
                clipped |= (allowed - wanted).abs() > 1e-9;
                *l = allowed;
            }
        }
        if !clipped {
            return;
        }
    }
}

/// The smallest `δ` with `Σ δᵢ dᵢ = want`, or the closest that exists if the directions are parallel.
fn min_norm(dirs: &[(f64, f64)], want: (f64, f64)) -> Option<Vec<f64>> {
    let first = dirs.first()?;
    let (mut sxx, mut sxy, mut syy) = (0.0, 0.0, 0.0);
    for d in dirs {
        sxx += d.0 * d.0;
        sxy += d.0 * d.1;
        syy += d.1 * d.1;
    }
    let det = sxx * syy - sxy * sxy;
    let trace = sxx + syy;
    if det.abs() > 1e-9 * trace * trace {
        let lambda = (
            (syy * want.0 - sxy * want.1) / det,
            (sxx * want.1 - sxy * want.0) / det,
        );
        Some(
            dirs.iter()
                .map(|d| d.0 * lambda.0 + d.1 * lambda.1)
                .collect(),
        )
    } else {
        // all runs point the same way (or opposite): only that component can be closed
        let unit = *first;
        let weight: f64 = dirs
            .iter()
            .map(|d| (d.0 * unit.0 + d.1 * unit.1).powi(2))
            .sum();
        let along = (unit.0 * want.0 + unit.1 * want.1) / weight;
        Some(
            dirs.iter()
                .map(|d| (d.0 * unit.0 + d.1 * unit.1) * along)
                .collect(),
        )
    }
}

/// The pieces for a straight run of `length` starting at `at`. The last piece ends exactly at the end of
/// the run and may overlap the one before it by less than 6.25 m; a run is covered with as few pieces as
/// that allows.
fn run_pieces(length: f64, at: Pose, straights: &[(String, Variant)]) -> Vec<FitPiece> {
    let eps = 1e-6;
    // (offset of the start along the run, index into the straights, longest first)
    let mut sizes: Vec<(f64, usize)> = Vec::new();
    let mut pos = 0.0;
    while length - pos > 25.0 + eps {
        sizes.push((pos, 0));
        pos += 25.0;
    }
    let rem = length - pos;
    if rem > eps {
        // quarter-lengths needed to cover what is left
        let units = (rem / 6.25 - eps).ceil().clamp(1.0, 4.0);
        let exact = (units * 6.25 - rem).abs() < eps;
        let alone = sizes.is_empty();
        let tail: &[usize] = match (f64_index(units), exact || !alone) {
            (1, _) => &[2],
            (2, true) => &[1],
            (2, false) => &[2, 2],
            (3, _) => &[1, 2],
            (_, true) => &[0],
            _ => &[1, 1],
        };
        let mut at_offset = pos;
        for (n, &i) in tail.iter().enumerate() {
            let size = STRAIGHTS.get(i).copied().unwrap_or(25.0);
            if n + 1 == tail.len() {
                // the last piece ends exactly at the end of the run
                at_offset = length - size;
            }
            sizes.push((at_offset, i));
            at_offset += size;
        }
    }
    let mut out = Vec::new();
    for (offset, i) in sizes {
        let Some((_, v)) = straights.get(i) else {
            continue;
        };
        let here = Pose {
            x: at.x + offset * at.heading.sin(),
            y: at.y + offset * at.heading.cos(),
            heading: at.heading,
        };
        out.push(v.place(here));
    }
    out
}

fn f64_index(v: f64) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a small index stored as f64"
    )]
    let i = v as usize;
    i
}

/// Builds the pieces of a result from its elements.
fn assemble(
    start: Pose,
    elems: &[Element],
    vars: &[Variant],
    straights: &[(String, Variant)],
) -> (Vec<FitPiece>, Pose) {
    let mut at = start;
    let mut pieces = Vec::new();
    for e in elems {
        match e {
            Element::Arc(i) => {
                if let Some(v) = vars.get(usize::from(*i)) {
                    let p = v.place(at);
                    at = p.end;
                    pieces.push(p);
                }
            }
            Element::Run(l) => {
                if *l > 1e-9 {
                    pieces.extend(run_pieces(*l, at, straights));
                    at = Pose {
                        x: at.x + l * at.heading.sin(),
                        y: at.y + l * at.heading.cos(),
                        heading: at.heading,
                    };
                }
            }
            Element::Planned(plan, _) => {
                // end to end: each piece starts where the one before ends
                for i in plan {
                    if let Some((_, v)) = straights.get(*i) {
                        let p = v.place(at);
                        at = p.end;
                        pieces.push(p);
                    }
                }
            }
        }
    }
    (pieces, at)
}

/// The straight pieces of the rules, longest first, as variants: for each length of the rules the piece nearest to
/// it (a model once, even when two lengths pick it). Falls back to the nearest lengths available.
fn straight_set(vars: &[Variant], rules: &FitRules) -> Vec<(String, Variant)> {
    let mut set: Vec<(String, Variant)> = rules
        .straights
        .iter()
        .filter_map(|want| {
            vars.iter()
                .filter(|v| v.straight)
                .min_by(|a, b| (a.chord - want).abs().total_cmp(&(b.chord - want).abs()))
                .map(|v| {
                    (
                        v.model.clone(),
                        Variant {
                            model: v.model.clone(),
                            straight: true,
                            start: v.start,
                            delta: v.delta,
                            turn: v.turn,
                            chord: v.chord,
                        },
                    )
                })
        })
        .collect();
    if rules.exact() {
        // every piece once; two lengths of the rules that pick the same model are one straight
        let mut seen: BTreeSet<String> = BTreeSet::new();
        set.retain(|(model, _)| seen.insert(model.clone()));
    }
    set
}

fn deviations(pieces: &[FitPiece], line: &Line) -> (f64, f64) {
    let mut d: Vec<f64> = Vec::new();
    for p in pieces {
        for q in [
            (p.start.x, p.start.y),
            (
                f64::midpoint(p.start.x, p.end.x),
                f64::midpoint(p.start.y, p.end.y),
            ),
            (p.end.x, p.end.y),
        ] {
            d.push(line.nearest(q, 0.0, line.length()).distance);
        }
    }
    d.sort_by(f64::total_cmp);
    let max = d.last().copied().unwrap_or(0.0);
    let median = d.get(d.len() / 2).copied().unwrap_or(0.0);
    (median, max)
}

/// The lengths that the straights of a rail add up to, to the millimetre: a table of the fewest pieces for each length.
struct Lattice {
    /// The lengths of the straights in millimetres, in the order of the straight set.
    units: Vec<i64>,
    /// The fewest pieces that add up to each length in millimetres, `u32::MAX` where none do.
    fewest: Vec<u32>,
    /// The index of the longest straight.
    longest: usize,
}

impl Lattice {
    /// The table for `straights` up to a little more than `reach_m`.
    fn new(straights: &[(String, Variant)], reach_m: f64) -> Option<Lattice> {
        let _span = tracing::debug_span!("fn.roadfit.lattice_new").entered();
        let to_units = |m: f64| -> Option<i64> {
            let u = (m / LATTICE_UNIT_M).round();
            (u.is_finite() && (1.0..1e9).contains(&u)).then_some(
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "a rounded length inside i64"
                )]
                {
                    u as i64
                },
            )
        };
        let units: Vec<i64> = straights
            .iter()
            .map(|(_, v)| to_units(v.chord))
            .collect::<Option<_>>()?;
        let longest = units
            .iter()
            .enumerate()
            .max_by_key(|(_, u)| **u)
            .map(|(i, _)| i)?;
        let cap = to_units(reach_m.clamp(1.0, LATTICE_CAP_M))?;
        let size = usize::try_from(cap).ok()?.checked_add(1)?;
        let mut fewest = vec![u32::MAX; size];
        if let Some(zero) = fewest.first_mut() {
            *zero = 0;
        }
        for at in 1..size {
            let mut best = u32::MAX;
            for u in &units {
                let Some(from) = usize::try_from(*u).ok().and_then(|u| at.checked_sub(u)) else {
                    continue;
                };
                if let Some(&n) = fewest.get(from)
                    && n != u32::MAX
                {
                    best = best.min(n + 1);
                }
            }
            if let Some(slot) = fewest.get_mut(at) {
                *slot = best;
            }
        }
        Some(Lattice {
            units,
            fewest,
            longest,
        })
    }

    /// The straights (indices) whose lengths add up to the length nearest to `target_m` that any combination
    /// reaches, in order from the longest, and the exact sum of their lengths in metres (`straights` as the table was
    /// made from). `None` if nothing is within [`LATTICE_REACH_MM`].
    fn nearest(
        &self,
        target_m: f64,
        slack_m: f64,
        straights: &[(String, Variant)],
    ) -> Option<(Vec<usize>, f64)> {
        let wanted = (target_m / LATTICE_UNIT_M).round();
        if !wanted.is_finite() || wanted < 0.0 || wanted > 1e12 {
            return None;
        }
        #[expect(clippy::cast_possible_truncation, reason = "checked above")]
        let mut wanted = wanted as i64;
        let top = i64::try_from(self.fewest.len().checked_sub(1)?).ok()?;
        let long = *self.units.get(self.longest)?;
        // a run longer than the table starts with the longest straights
        let mut plan: Vec<usize> = Vec::new();
        if wanted > top {
            let extra = (wanted - top + long - 1) / long;
            for _ in 0..extra {
                plan.push(self.longest);
            }
            wanted -= extra * long;
        }
        let reached = |at: i64| {
            usize::try_from(at)
                .ok()
                .and_then(|i| self.fewest.get(i))
                .is_some_and(|n| *n != u32::MAX)
        };
        let mut found = None;
        // with slack: the fewest pieces within it of the target (the nearest of those), if any length there is reached
        let slack = (slack_m.max(0.0) / LATTICE_UNIT_M).round().min(1e6);
        #[expect(clippy::cast_possible_truncation, reason = "a rounded value below 1e6")]
        let slack = slack as i64;
        if slack > 0 {
            found = (wanted - slack..=(wanted + slack).min(top))
                .filter_map(|at| {
                    let n = *self.fewest.get(usize::try_from(at).ok()?)?;
                    (n != u32::MAX).then_some((n, (at - wanted).abs(), at))
                })
                .min()
                .map(|(_, _, at)| at);
        }
        for d in 0..=LATTICE_REACH_MM {
            if found.is_some() {
                break;
            }
            if reached(wanted - d) {
                found = Some(wanted - d);
                break;
            }
            if wanted + d <= top && reached(wanted + d) {
                found = Some(wanted + d);
                break;
            }
        }
        let mut at = found?;
        // walk back through the table, taking the longest straight that stays on a shortest way
        let mut order: Vec<usize> = (0..self.units.len()).collect();
        order.sort_by_key(|i| std::cmp::Reverse(self.units.get(*i).copied().unwrap_or(0)));
        while at > 0 {
            let here = *self.fewest.get(usize::try_from(at).ok()?)?;
            let next = order.iter().find_map(|&i| {
                let from = at - self.units.get(i).copied()?;
                let n = *self.fewest.get(usize::try_from(from).ok()?)?;
                (n != u32::MAX && n + 1 == here).then_some((i, from))
            })?;
            plan.push(next.0);
            at = next.1;
        }
        let sum = plan
            .iter()
            .filter_map(|i| straights.get(*i))
            .map(|(_, v)| v.chord)
            .sum();
        Some((plan, sum))
    }
}

/// Covers every straight run of `elems` with straights that add up to a length near it, one run after the other,
/// and after each run closes the free runs after it on `goal` again, so that a run's rest is made up in the next one.
/// `false` when a run has no sum of straights anywhere near it: such a fit must not be used (a rail never overlaps).
fn snap_runs(
    start: Pose,
    elems: &mut [Element],
    vars: &[Variant],
    goal: Option<(f64, f64)>,
    lattice: &Lattice,
    straights: &[(String, Variant)],
    (min_run, slack_m): (f64, f64),
) -> bool {
    for i in 0..elems.len() {
        let Some(Element::Run(target)) = elems.get(i) else {
            continue;
        };
        let target = *target;
        let Some((plan, sum)) = lattice.nearest(target, slack_m, straights) else {
            return false;
        };
        if let Some(e) = elems.get_mut(i) {
            *e = Element::Planned(plan, sum);
        }
        if let Some(g) = goal {
            close(start, elems, vars, g, min_run);
        }
    }
    true
}

/// A candidate closed on the goal, its runs covered, and scored.
struct Closed {
    score: f64,
    elems: Vec<Element>,
    end: Pose,
    /// It meets the goal within the closure tolerance of a rail.
    meets_goal: bool,
}

/// What closing the candidates of a search on the goal needs.
struct Closing<'a> {
    start: Pose,
    vars: &'a [Variant],
    straights: &'a [(String, Variant)],
    lattice: Option<&'a Lattice>,
    goal_pose: Option<Pose>,
    goal_point: Option<(f64, f64)>,
    rules: &'a FitRules,
    line: &'a Line,
    min_run: f64,
    exact: bool,
}

impl Closing<'_> {
    /// One candidate: closed on the goal, its runs covered, scored; `None` when a run cannot be covered.
    fn close_one(&self, found: &Found) -> Option<Closed> {
        let (start, vars) = (self.start, self.vars);
        let elems = {
            let _closure_span = tracing::debug_span!("fn.roadfit.closure").entered();
            let mut elems = elements(found, vars);
            if let Some(g) = self.goal_point {
                close(start, &mut elems, vars, g, self.min_run);
            }
            if let Some(lattice) = self.lattice
                && !snap_runs(
                    start,
                    &mut elems,
                    vars,
                    self.goal_point,
                    lattice,
                    self.straights,
                    (self.min_run, self.rules.slack_m),
                )
            {
                return None;
            }
            elems
        };
        let _score_span = tracing::debug_span!("fn.roadfit.score").entered();
        let (_, end) = walk(start, &elems, vars);
        let (gap_m, heading_error_deg) = miss(end, self.goal_pose, self.goal_point);
        let score =
            gap_m + 0.2 * heading_error_deg + 1e-3 * found.cost / self.line.length().max(1.0);
        let closed = self.exact
            && gap_m <= self.rules.end_closure_m
            && heading_error_deg <= KINK_TOLERATED_DEG;
        Some(Closed {
            score,
            elems,
            end,
            meets_goal: closed,
        })
    }

    /// The score of the closed road row `c` with what it pays for its distance from the line, both ways round: the
    /// pieces beside the line, and line that no piece is near. A row that reaches `limit` cannot win, and is not measured
    /// further.
    fn score_off_line(&self, c: &Closed, limit: f64) -> f64 {
        let (pieces, _) = assemble(self.start, &c.elems, self.vars, self.straights);
        let (_, off_m) = deviations(&pieces, self.line);
        let score = c.score + ROAD_OFF_LINE_COST_PER_M * (off_m - ROAD_OFF_LINE_FREE_M).max(0.0);
        if score >= limit {
            return score;
        }
        let enough = ROAD_OFF_LINE_FREE_M + (limit - score) / ROAD_OFF_LINE_COST_PER_M;
        score
            + ROAD_OFF_LINE_COST_PER_M
                * (left_out(&pieces, self.line, enough) - ROAD_OFF_LINE_FREE_M).max(0.0)
    }

    /// The best of the candidates, which come in the order of their cost. For a rail the first that closes is the
    /// cheapest that does, and it is taken over a cheaper one that does not. For a road the lowest score wins: the gap,
    /// the heading error, the distance from the line beyond [`ROAD_OFF_LINE_FREE_M`] and, barely, the cost.
    ///
    /// A long line closes its candidates a batch at a time on the threads (the work of one grows with the line); the
    /// batch is judged in the order of the candidates, so the result is the one the one-by-one loop gives.
    fn best(&self, found_list: &[Found]) -> Option<(f64, Vec<Element>, Pose)> {
        let _closure_loop_span = tracing::debug_span!("fn.roadfit.closure_loop").entered();
        let batch = if self.line.length() > LINEAR_FROM_M {
            CLOSURE_BATCH
        } else {
            1
        };
        let mut best: Option<(f64, Vec<Element>, Pose)> = None;
        for chunk in found_list.chunks(batch) {
            let tried: Vec<Option<Closed>> = if batch > 1 {
                chunk.par_iter().map(|f| self.close_one(f)).collect()
            } else {
                chunk.iter().map(|f| self.close_one(f)).collect()
            };
            // the distance from the line only adds, so it is measured only for a road row that can still win; the rows
            // of a batch against the best before it, on the threads, which changes no choice
            let mut tried: Vec<Closed> = tried.into_iter().flatten().collect();
            if !self.exact {
                let limit = best.as_ref().map_or(f64::INFINITY, |(s, _, _)| *s);
                let off_line = |c: &mut Closed| {
                    if c.score < limit {
                        c.score = self.score_off_line(c, limit);
                    }
                };
                if batch > 1 {
                    tried.par_iter_mut().for_each(off_line);
                } else {
                    tried.iter_mut().for_each(off_line);
                }
            }
            for c in tried {
                if c.meets_goal {
                    return Some((c.score, c.elems, c.end));
                }
                if best.as_ref().is_none_or(|(s, _, _)| c.score < *s) {
                    best = Some((c.score, c.elems, c.end));
                }
            }
        }
        best
    }
}

/// Fits pieces to `path`, starting at `start`, with the rules of roads ([`FitRules::road`]).
///
/// A poor fit is a result, not an error: look at [`StretchFit::gap_m`] and the deviations.
///
/// # Errors
/// [`FitError`] only for input that cannot be fitted at all.
pub fn fit_line(
    path: &[(f64, f64)],
    start: Pose,
    goal: EndGoal,
    pieces: &[RoadPiece],
) -> Result<StretchFit, FitError> {
    fit_line_with(path, start, goal, pieces, &FitRules::road())
}

/// Fits pieces to `path`, starting at `start`, as `rules` say.
///
/// With the rules of a road the last piece of a straight run may overlap the one before it. With the rules of a rail
/// ([`FitRules::for_family`]) the pieces of a run are straights of the set that add up to the run's length, end to end:
/// the runs are solved as for a road, then covered one after the other with the sum of straights nearest to the run
/// (to the millimetre), and the runs after it are solved again, so that what one run cannot make up the next does. The
/// end meets `goal` within [`FitRules::end_closure_m`] when the straights' sums allow it; a poor fit is a result (see
/// [`StretchFit::gap_m`] and the deviations), and the caller judges it against [`FitRules::lateral_tolerance_m`].
///
/// # Errors
/// [`FitError`] only for input that cannot be fitted at all.
pub fn fit_line_with(
    path: &[(f64, f64)],
    start: Pose,
    goal: EndGoal,
    pieces: &[RoadPiece],
    rules: &FitRules,
) -> Result<StretchFit, FitError> {
    let _span = tracing::debug_span!("fn.roadfit.fit_line_with").entered();
    if path.len() < 2 {
        return Err(FitError::TooFewPoints);
    }
    let exact = rules.exact();
    let goal_pose = match goal {
        EndGoal::Fixed(p) => Some(p),
        EndGoal::Free | EndGoal::Point(_) => None,
    };
    let goal_point = match goal {
        EndGoal::Fixed(p) => Some((p.x, p.y)),
        EndGoal::Point(p) => Some(p),
        EndGoal::Free => None,
    };
    let finite = |p: &Pose| p.x.is_finite() && p.y.is_finite() && p.heading.is_finite();
    if path.iter().any(|p| !p.0.is_finite() || !p.1.is_finite())
        || !finite(&start)
        || goal_pose.is_some_and(|g| !finite(&g))
        || goal_point.is_some_and(|g| !g.0.is_finite() || !g.1.is_finite())
    {
        return Err(FitError::NotFinite);
    }
    let vars = variants(pieces, exact);
    let straights = straight_set(&vars, rules);
    if straights.is_empty() || !vars.iter().any(|v| v.straight) {
        return Err(FitError::NoPieces);
    }
    let line = Line::new(path);
    let lattice = if exact {
        Some(Lattice::new(&straights, line.length() * 1.2 + 100.0).ok_or(FitError::NoPieces)?)
    } else {
        None
    };
    let shortest = straights
        .iter()
        .map(|(_, v)| v.chord)
        .fold(f64::INFINITY, f64::min);
    let min_run = if exact { shortest } else { MIN_RUN_M };
    let pace = Pace {
        pull_m: rules.goal_pull_m,
        passing: !exact && goal_pose.is_some(),
    };
    let found_list = search(&line, start, goal_pose, &vars, pace);
    let closing = Closing {
        start,
        vars: &vars,
        straights: &straights,
        lattice: lattice.as_ref(),
        goal_pose,
        goal_point,
        rules,
        line: &line,
        min_run,
        exact,
    };
    let mut best = closing.best(&found_list);
    let missed = best.as_ref().is_some_and(|(_, _, end)| {
        let (gap, heading) = miss(*end, goal_pose, goal_point);
        gap > GAP_TOLERATED_M || heading > KINK_TOLERATED_DEG
    });
    if missed && !exact && goal_pose.is_some() && rules.goal_pull_m < ROAD_LONG_PULL_M {
        let again = closing.best(&search(
            &line,
            start,
            goal_pose,
            &vars,
            Pace {
                pull_m: ROAD_LONG_PULL_M,
                passing: goal_pose.is_some(),
            },
        ));
        if let Some(again) = again
            && best.as_ref().is_some_and(|(score, _, _)| again.0 < *score)
        {
            best = Some(again);
        }
    }
    let (_, elems, end) = best.ok_or(FitError::NoPieces)?;
    let _assemble_span = tracing::debug_span!("fn.roadfit.assemble").entered();
    let (pieces, _) = assemble(start, &elems, &vars, &straights);
    let (gap_m, heading_error_deg) = miss(end, goal_pose, goal_point);
    let (median_deviation_m, max_deviation_m) = deviations(&pieces, &line);
    Ok(StretchFit {
        pieces,
        gap_m,
        heading_error_deg,
        median_deviation_m,
        max_deviation_m,
    })
}

/// The key of one fit: SHA-256 over every input of [`fit_line_with`] in a fixed byte form, after [`FIT_EPOCH`] and
/// the version of this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FitKey(pub [u8; 32]);

/// Hashes every input of [`fit_line_with`] into a [`FitKey`].
///
/// Every list and string is length-prefixed; all numbers use their little-endian IEEE 754 bit pattern.
#[must_use]
pub fn fit_key(
    path: &[(f64, f64)],
    start: Pose,
    goal: EndGoal,
    pieces: &[RoadPiece],
    rules: &FitRules,
) -> FitKey {
    let mut h = Sha256::new();
    let put_len = |h: &mut Sha256, n: usize| {
        h.update(u64::try_from(n).unwrap_or(u64::MAX).to_le_bytes());
    };
    let put_num = |h: &mut Sha256, v: f64| {
        h.update(v.to_bits().to_le_bytes());
    };
    let put_str = |h: &mut Sha256, s: &str| {
        put_len(h, s.len());
        h.update(s.as_bytes());
    };
    let put_pose = |h: &mut Sha256, p: Pose| {
        put_num(h, p.x);
        put_num(h, p.y);
        put_num(h, p.heading);
    };
    let put_port = |h: &mut Sha256, p: Port| {
        put_num(h, p.x);
        put_num(h, p.z);
        put_num(h, p.heading);
    };

    h.update(b"naves-fit-1");
    h.update(FIT_EPOCH.to_le_bytes());
    put_str(&mut h, env!("CARGO_PKG_VERSION"));
    put_len(&mut h, path.len());
    for &(x, y) in path {
        put_num(&mut h, x);
        put_num(&mut h, y);
    }
    put_pose(&mut h, start);
    match goal {
        EndGoal::Free => h.update([0u8]),
        EndGoal::Fixed(p) => {
            h.update([1u8]);
            put_pose(&mut h, p);
        }
        EndGoal::Point((x, y)) => {
            h.update([2u8]);
            put_num(&mut h, x);
            put_num(&mut h, y);
        }
    }
    put_len(&mut h, pieces.len());
    for piece in pieces {
        put_str(&mut h, &piece.model);
        put_str(&mut h, piece.family.prefix());
        let kind = match piece.kind {
            PieceKind::Straight => "Straight",
            PieceKind::Arc => "Arc",
            PieceKind::EndCap => "EndCap",
        };
        put_str(&mut h, kind);
        put_num(&mut h, piece.width);
        put_port(&mut h, piece.start);
        put_port(&mut h, piece.end);
    }
    put_len(&mut h, rules.straights.len());
    for &straight in &rules.straights {
        put_num(&mut h, straight);
    }
    put_num(&mut h, rules.max_overlap_m);
    put_num(&mut h, rules.lateral_tolerance_m);
    put_num(&mut h, rules.end_closure_m);
    put_num(&mut h, rules.slack_m);
    put_num(&mut h, rules.goal_pull_m);

    FitKey(h.finalize().into())
}

/// One fit request for [`FitMemo::prefetch`]: `(path, start, goal)`.
pub type FitAsk = (Vec<(f64, f64)>, Pose, EndGoal);

/// Where fits are kept beyond one build ([`FitMemo::with_store`]).
///
/// The store is behind the memo: a fit that is in memory is used from there, then the store is asked, and only then is
/// a fit made. What a store returns is untrusted input, so [`FitMemo`] checks it with [`check_fit`] before it uses it.
pub trait FitStore: Send + Sync {
    /// The fit this store keeps for `key`, if any.
    fn get(&self, key: &FitKey) -> Option<StretchFit>;
    /// Keeps `fit` for `key`. `put` never fails: a store that cannot write says so in its log.
    fn put(&self, key: &FitKey, fit: &StretchFit);
}

/// Whether `fit` may be used for `pieces`: every piece's model is one of them, every number is finite, and the fit has
/// at most [`MAX_STORED_PIECES`] pieces. A fit read from a [`FitStore`] is untrusted input.
#[must_use]
pub fn check_fit(fit: &StretchFit, pieces: &[RoadPiece]) -> bool {
    let finite = |p: &Pose| p.x.is_finite() && p.y.is_finite() && p.heading.is_finite();
    fit.pieces.len() <= MAX_STORED_PIECES
        && [
            fit.gap_m,
            fit.heading_error_deg,
            fit.median_deviation_m,
            fit.max_deviation_m,
        ]
        .iter()
        .all(|v| v.is_finite())
        && fit.pieces.iter().all(|piece| {
            finite(&piece.origin)
                && finite(&piece.start)
                && finite(&piece.end)
                && pieces.iter().any(|p| p.model == piece.model)
        })
}

struct MemoEntry {
    result: Result<StretchFit, FitError>,
    /// Whether [`FitMemo::fit`] handed this entry out already (so that it is counted once).
    claimed: bool,
    /// Whether the fit was read from the memo's store rather than made.
    from_store: bool,
}

/// The fits of one build, by key. Thread-safe; the lock is not held while a fit is made.
pub struct FitMemo {
    entries: Mutex<BTreeMap<FitKey, MemoEntry>>,
    store: Option<Arc<dyn FitStore>>,
    asked: AtomicU64,
    made: AtomicU64,
    stored: AtomicU64,
}

impl Default for FitMemo {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for FitMemo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (asked, made, stored) = self.counts();
        f.debug_struct("FitMemo")
            .field("asked", &asked)
            .field("made", &made)
            .field("stored", &stored)
            .finish()
    }
}

impl FitMemo {
    /// Creates an empty memo: nothing remembered, and no store.
    #[must_use]
    pub fn new() -> FitMemo {
        FitMemo {
            entries: Mutex::new(BTreeMap::new()),
            store: None,
            asked: AtomicU64::new(0),
            made: AtomicU64::new(0),
            stored: AtomicU64::new(0),
        }
    }

    /// Creates an empty memo that keeps the fits of this build in `store` and asks it before it makes one.
    #[must_use]
    pub fn with_store(store: Arc<dyn FitStore>) -> FitMemo {
        FitMemo {
            store: Some(store),
            ..FitMemo::new()
        }
    }

    /// An empty memo with the same store, for the next build.
    #[must_use]
    pub fn fresh(&self) -> FitMemo {
        FitMemo {
            store: self.store.clone(),
            ..FitMemo::new()
        }
    }

    /// [`fit_line_with`]'s result: the remembered one, the stored one, or made, remembered and kept.
    ///
    /// # Errors
    /// [`FitError`] when [`fit_line_with`] returns an error for these inputs.
    pub fn fit(
        &self,
        path: &[(f64, f64)],
        start: Pose,
        goal: EndGoal,
        pieces: &[RoadPiece],
        rules: &FitRules,
    ) -> Result<StretchFit, FitError> {
        let _span = tracing::debug_span!("fn.roadfit.fit_memo").entered();
        self.asked.fetch_add(1, AtomicOrdering::Relaxed);
        let key = fit_key(path, start, goal, pieces, rules);
        if let Some(result) = self.claim(&key) {
            return result;
        }
        if let Some(fit) = self.stored_fit(&key, pieces) {
            return self.remember(key, Ok(fit), true);
        }
        let result = fit_line_with(path, start, goal, pieces, rules);
        if let (Ok(fit), Some(store)) = (&result, self.store.as_ref()) {
            store.put(&key, fit);
        }
        self.remember(key, result, false)
    }

    /// The store's fit for `key`, if it holds one that [`check_fit`] accepts (`None` without a store).
    fn stored_fit(&self, key: &FitKey, pieces: &[RoadPiece]) -> Option<StretchFit> {
        let fit = self.store.as_ref()?.get(key)?;
        if check_fit(&fit, pieces) {
            return Some(fit);
        }
        tracing::debug!(
            pieces = pieces.len(),
            "a stored fit does not fit the pieces of this line; it is made again"
        );
        None
    }

    /// Hands out the remembered fit for `key`, counting it the first time it is handed out.
    fn claim(&self, key: &FitKey) -> Option<Result<StretchFit, FitError>> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = entries.get_mut(key)?;
        let first = !entry.claimed;
        entry.claimed = true;
        let out = entry.result.clone();
        let from_store = entry.from_store;
        drop(entries);
        if first {
            self.count(from_store);
        }
        Some(out)
    }

    /// Remembers `result` for `key` and hands it out, counting it the first time it is handed out.
    fn remember(
        &self,
        key: FitKey,
        result: Result<StretchFit, FitError>,
        from_store: bool,
    ) -> Result<StretchFit, FitError> {
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        match entries.entry(key) {
            Entry::Vacant(slot) => {
                slot.insert(MemoEntry {
                    result: result.clone(),
                    claimed: true,
                    from_store,
                });
                drop(entries);
                self.count(from_store);
                result
            }
            Entry::Occupied(mut slot) => {
                let entry = slot.get_mut();
                let first = !entry.claimed;
                entry.claimed = true;
                let out = entry.result.clone();
                let from_store = entry.from_store;
                drop(entries);
                if first {
                    self.count(from_store);
                }
                out
            }
        }
    }

    /// Counts one fit that [`FitMemo::fit`] hands out: `stored` for one the store held, `made` for one that was made.
    fn count(&self, from_store: bool) {
        if from_store {
            self.stored.fetch_add(1, AtomicOrdering::Relaxed);
        } else {
            self.made.fetch_add(1, AtomicOrdering::Relaxed);
        }
    }

    /// Fits every uncached entry in `asks` in parallel (from the store where it holds one) and remembers the results.
    ///
    /// Does not change `asked`, `made` or `stored`; a prefetched fit is counted when [`FitMemo::fit`] first returns
    /// it.
    pub fn prefetch(&self, asks: &[FitAsk], pieces: &[RoadPiece], rules: &FitRules) {
        struct Pending<'a> {
            key: FitKey,
            path: &'a [(f64, f64)],
            start: Pose,
            goal: EndGoal,
        }

        if asks.is_empty() {
            return;
        }
        let keyed: Vec<Pending<'_>> = asks
            .iter()
            .map(|(path, start, goal)| Pending {
                key: fit_key(path.as_slice(), *start, *goal, pieces, rules),
                path: path.as_slice(),
                start: *start,
                goal: *goal,
            })
            .collect();
        let mut missing: Vec<Pending<'_>> = Vec::new();
        {
            let entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
            let mut seen = BTreeSet::new();
            for item in keyed {
                if !entries.contains_key(&item.key) && seen.insert(item.key) {
                    missing.push(item);
                }
            }
        }
        if missing.is_empty() {
            return;
        }
        // a fit is kept where it is made: a worker thread writes its own file, which is most of what a cold build
        // would otherwise do one file after the other when the fits are done
        let one = |item: Pending<'_>| -> (FitKey, Result<StretchFit, FitError>, bool) {
            if let Some(fit) = self.stored_fit(&item.key, pieces) {
                return (item.key, Ok(fit), true);
            }
            let result = fit_line_with(item.path, item.start, item.goal, pieces, rules);
            if let (Ok(fit), Some(store)) = (&result, self.store.as_ref()) {
                store.put(&item.key, fit);
            }
            (item.key, result, false)
        };
        let fitted: Vec<(FitKey, Result<StretchFit, FitError>, bool)> = if missing.len() == 1 {
            missing.into_iter().map(one).collect()
        } else {
            missing.into_par_iter().map(one).collect()
        };
        let mut entries = self.entries.lock().unwrap_or_else(PoisonError::into_inner);
        for (key, result, from_store) in fitted {
            entries.entry(key).or_insert(MemoEntry {
                result,
                claimed: false,
                from_store,
            });
        }
    }

    /// `(asked, made, stored)`: total requests, distinct fits that [`FitMemo::fit`] handed out that were made, and
    /// distinct fits it handed out that the store held. A prefetched fit counts once it is asked, and a fit from the
    /// store is never `made`, so the counts do not depend on how many threads made them.
    #[must_use]
    pub fn counts(&self) -> (u64, u64, u64) {
        (
            self.asked.load(AtomicOrdering::Relaxed),
            self.made.load(AtomicOrdering::Relaxed),
            self.stored.load(AtomicOrdering::Relaxed),
        )
    }
}

/// The distance of `end` from the goal and the difference of the headings (0 for a goal that is only a position, or
/// none).
fn miss(end: Pose, goal_pose: Option<Pose>, goal_point: Option<(f64, f64)>) -> (f64, f64) {
    let gap = goal_point.map_or(0.0, |g| (end.x - g.0).hypot(end.y - g.1));
    let heading = goal_pose.map_or(0.0, |g| wrap(end.heading - g.heading).abs().to_degrees());
    (gap, heading)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic generator, so that the tests need no input and no dependency.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 11
        }

        /// A number in `[0, 1)`.
        fn unit(&mut self) -> f64 {
            #[expect(clippy::cast_precision_loss, reason = "53 bits of a generator")]
            let v = self.next() as f64 / (1u64 << 53) as f64;
            v
        }

        fn below(&mut self, n: usize) -> usize {
            usize::try_from(self.next()).unwrap_or(0) % n.max(1)
        }
    }

    fn same(a: &Near, b: &Near) -> bool {
        a.distance.to_bits() == b.distance.to_bits()
            && a.s.to_bits() == b.s.to_bits()
            && a.tangent.to_bits() == b.tangent.to_bits()
    }

    /// A random walk on a coarse grid (so that points repeat and distances tie) or on a fine one.
    fn walk_line(rng: &mut Lcg, points: usize, coarse: bool) -> Vec<(f64, f64)> {
        let (mut x, mut y) = (0.0_f64, 0.0_f64);
        let mut out = Vec::with_capacity(points);
        for _ in 0..points {
            if coarse {
                x += (f64::from(u8::try_from(rng.below(5)).unwrap_or(0)) - 2.0) * 2.0;
                y += (f64::from(u8::try_from(rng.below(5)).unwrap_or(0)) - 2.0) * 2.0;
            } else {
                x += rng.unit() * 8.0 - 3.0;
                y += rng.unit() * 8.0 - 3.0;
            }
            out.push((x, y));
        }
        out
    }

    #[test]
    fn nearest_is_bitwise_the_scan() {
        let mut rng = Lcg(20_261_121);
        for round in 0..400 {
            let count = [0, 1, 2, 3, 17, 33, 100, 300, 700][round % 9];
            let points = walk_line(&mut rng, count, round % 2 == 0);
            let line = Line::new(&points);
            let total = line.length();
            for _ in 0..40 {
                let point = if rng.below(3) == 0 {
                    // exactly on a vertex, or on the grid
                    points
                        .get(rng.below(points.len()))
                        .copied()
                        .unwrap_or((1.0, 1.0))
                } else {
                    (rng.unit() * 200.0 - 50.0, rng.unit() * 200.0 - 50.0)
                };
                let vertex = line
                    .along
                    .get(rng.below(line.along.len()))
                    .copied()
                    .unwrap_or(0.0);
                let windows = [
                    (0.0, total),
                    (0.0, WINDOW_M),
                    (rng.unit() * total, rng.unit() * total),
                    (rng.unit() * total, total + 10.0),
                    (-5.0, rng.unit() * total),
                    (vertex, vertex),
                    (vertex, vertex + 30.0),
                    (vertex - 30.0, vertex),
                    (total + 1.0, total + 5.0),
                    (-9.0, -1.0),
                    (total, total),
                    (0.0, 0.0),
                ];
                for (lo, hi) in windows {
                    // `clamp` (also in the scan) panics for `lo > hi`; no caller passes one
                    let (lo, hi) = if lo > hi { (hi, lo) } else { (lo, hi) };
                    let (new, old) = (
                        line.nearest(point, lo, hi),
                        line.nearest_reference(point, lo, hi),
                    );
                    assert!(same(&new, &old), "round {round} window {lo} {hi}");
                }
            }
        }
    }

    #[test]
    fn a_window_that_is_not_one_finds_nothing_instead_of_panicking() {
        let line = Line::new(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)]);
        // `lo > hi` over a segment, and windows with a NaN end
        for (lo, hi) in [
            (8.0, 6.0),
            (f64::NAN, 10.0),
            (0.0, f64::NAN),
            (f64::NAN, f64::NAN),
        ] {
            let near = line.nearest((5.0, 3.0), lo, hi);
            assert!(near.distance.is_infinite(), "window {lo} {hi}");
        }
        // a proper window still finds the point
        assert!((line.nearest((5.0, 3.0), 0.0, 20.0).distance - 3.0).abs() < 1e-12);
    }

    #[test]
    fn nearest_keeps_the_first_of_equal_segments() {
        // the same square traced twice: a point at its centre is equally far from all eight sides
        let square = [
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (0.0, 10.0),
            (0.0, 0.0),
        ];
        let mut points: Vec<(f64, f64)> = Vec::new();
        for _ in 0..40 {
            points.extend_from_slice(&square);
        }
        let line = Line::new(&points);
        let (new, old) = (
            line.nearest((5.0, 5.0), 0.0, line.length()),
            line.nearest_reference((5.0, 5.0), 0.0, line.length()),
        );
        assert!(same(&new, &old));
        assert!((new.s - 5.0).abs() < 1e-12);
    }

    #[test]
    fn nearest_is_the_scan() {
        let mut rng = Lcg(202_612_142);
        // 100 lines of 2..=2000 points × 50 queries each = 5 000 random points and windows,
        // plus `-0.0`, single-segment windows, joint hits, and equal distances to two segments.
        let mut queries = 0_usize;
        for round in 0..100_usize {
            let count = match round {
                0 => 2,
                1 => 2000,
                _ => 2 + rng.below(1999),
            };
            let points = walk_line(&mut rng, count, round % 2 == 0);
            let line = Line::new(&points);
            let total = line.length();
            let segments = points.len().saturating_sub(1);
            for q in 0..50_usize {
                let point = match q % 6 {
                    0 => points
                        .get(rng.below(points.len()))
                        .copied()
                        .unwrap_or((0.0, 0.0)),
                    1 => (-0.0, -0.0),
                    2 => {
                        let a = points[0];
                        (-a.0 - 0.0, -a.1 - 0.0)
                    }
                    _ => (rng.unit() * 400.0 - 100.0, rng.unit() * 400.0 - 100.0),
                };
                let seg = rng.below(segments.max(1));
                let seg_lo = line.along.get(seg).copied().unwrap_or(0.0);
                let seg_hi = line.along.get(seg + 1).copied().unwrap_or(total);
                let (lo, hi) = match q % 8 {
                    0 => (-0.0, -0.0),
                    1 => (-0.0, total),
                    2 => (seg_lo, seg_hi),
                    3 => (seg_lo, seg_lo),
                    4 => (0.0, total),
                    5 => (total + 1.0, total + 5.0),
                    6 => (-5.0, -1.0),
                    _ => {
                        let a = rng.unit() * total;
                        let b = (a + rng.unit() * 60.0).min(total + 5.0);
                        (a, b)
                    }
                };
                let got = line.nearest(point, lo, hi);
                let want = line.nearest_reference(point, lo, hi);
                assert!(
                    same(&got, &want),
                    "round {round} query {q} point {point:?} window ({lo:?}, {hi:?}): got ({}, {}, {}), want ({}, {}, {})",
                    got.distance,
                    got.s,
                    got.tangent,
                    want.distance,
                    want.s,
                    want.tangent,
                );
                if !lo.is_nan() && !hi.is_nan() && lo <= hi {
                    let first = line.first_for(lo);
                    let last = line.last_from(first, hi);
                    let got_window = line.nearest_in(point, lo, hi, first, last);
                    assert!(
                        same(&got_window, &want),
                        "round {round} query {q} window-in ({lo:?}, {hi:?}) first {first} last {last}"
                    );
                }
                queries += 1;
            }
        }
        assert_eq!(queries, 5000);
        nearest_edge_and_large_offset_cases();
    }

    fn nearest_edge_and_large_offset_cases() {
        // Equal distances to two segments, `-0.0` coordinates, and single-segment windows.
        let symmetric = Line::new(&[(0.0, 0.0), (0.0, 10.0), (10.0, 10.0), (10.0, 0.0)]);
        for (point, lo, hi) in [
            ((5.0, 5.0), 0.0, symmetric.length()),
            ((5.0, 5.0), 10.0, 20.0),
            ((-0.0, 0.0), -0.0, 10.0),
            ((0.0, 10.0), 0.0, symmetric.length()),
        ] {
            let got = symmetric.nearest(point, lo, hi);
            let want = symmetric.nearest_reference(point, lo, hi);
            assert!(same(&got, &want), "symmetric point {point:?} ({lo}, {hi})");
        }

        // Large-coordinate shifts (`1e4`, `1e6`, `2e7`) exercise both the map-scale box-reject path
        // and the `!use_box_reject` fallback path, plus a relative near-tie within `1e-8` that hits
        // `NearestBest::consider`'s `hypot` fallback.
        for shift in [(1e4, 1e4), (1e6, -1e6), (2e7, 2e7)] {
            let shifted_pts: Vec<(f64, f64)> = (0..40)
                .map(|i| {
                    (
                        shift.0 + f64::from(i) * 12.0,
                        shift.1 + f64::from(i % 5) * 4.0,
                    )
                })
                .collect();
            let shifted = Line::new(&shifted_pts);
            let query = (shift.0 + 185.0, shift.1 + 7.5);
            let got = shifted.nearest(query, 0.0, shifted.length());
            let want = shifted.nearest_reference(query, 0.0, shifted.length());
            assert!(same(&got, &want), "shifted {shift:?}");
        }
        let near_tie = Line::new(&[
            (0.0, 2.0 + 1e-10),
            (10.0, 2.0 + 1e-10),
            (10.0, 0.0),
            (0.0, 0.0),
        ]);
        let tie_pt = (5.0, 1.0);
        assert!(same(
            &near_tie.nearest(tie_pt, 0.0, near_tie.length()),
            &near_tie.nearest_reference(tie_pt, 0.0, near_tie.length())
        ));
    }

    fn same_state(a: &State, b: &State) -> bool {
        a.node == b.node
            && a.pose.x.to_bits() == b.pose.x.to_bits()
            && a.pose.y.to_bits() == b.pose.y.to_bits()
            && a.pose.heading.to_bits() == b.pose.heading.to_bits()
            && a.s.to_bits() == b.s.to_bits()
            && a.cost.to_bits() == b.cost.to_bits()
    }

    fn random_candidates(rng: &mut Lcg, round: usize, total: f64) -> Vec<Candidate> {
        let count = match round {
            0 => 0,
            1 => 1,
            _ if round.is_multiple_of(50) => 200 + rng.below(200),
            _ => rng.below(120),
        };
        let one_bucket = round.is_multiple_of(4);
        let wide_span = round.is_multiple_of(97);
        let middle_span = round.is_multiple_of(13);
        let include_nan = round.is_multiple_of(17);
        let include_neg_zero = round.is_multiple_of(7);

        let mut candidates = Vec::with_capacity(count);
        for idx in 0..count {
            let bucket = if one_bucket {
                5
            } else if wide_span {
                i64::try_from(rng.below(10_000)).unwrap_or(0)
            } else if middle_span {
                i64::try_from(rng.below(500)).unwrap_or(0)
            } else {
                i64::try_from(rng.below(6)).unwrap_or(0)
            };
            let s = if rng.below(10) == 0 {
                total - FINISH_M + rng.unit() * 5.0
            } else {
                f64::from(i32::try_from(bucket).unwrap_or(0)) * BUCKET_M + rng.unit() * 4.9
            };
            let cost = if include_nan && rng.below(8) == 0 {
                if rng.below(2) == 0 {
                    f64::NAN
                } else {
                    -f64::NAN
                }
            } else if include_neg_zero && rng.below(6) == 0 {
                -0.0
            } else {
                match rng.below(6) {
                    0 => 0.0,
                    1 => 10.0,
                    2 => 10.0 + COST_MARGIN,
                    3 => 10.0 + COST_MARGIN + 1e-9,
                    _ => rng.unit() * 40.0,
                }
            };
            let qx = i64::try_from(rng.below(4)).unwrap_or(0);
            let qy = i64::try_from(rng.below(4)).unwrap_or(0);
            let qh = i64::try_from(rng.below(3)).unwrap_or(0);
            let parent = u32::try_from(idx / 16).unwrap_or(0);
            let variant = u16::try_from(idx % 16).unwrap_or(0);
            candidates.push(Candidate {
                state: State {
                    node: 0,
                    pose: Pose {
                        x: rng.unit() * 100.0,
                        y: rng.unit() * 100.0,
                        heading: rng.unit() * TAU - PI,
                    },
                    s,
                    cost,
                },
                parent,
                variant,
                bucket,
                key: (bucket, qx, qy, qh),
            });
        }
        // Shuffle input order so the sort is always exercised.
        for i in (1..candidates.len()).rev() {
            let j = rng.below(i + 1);
            candidates.swap(i, j);
        }
        candidates
    }

    #[test]
    fn the_pruned_step_keeps_what_the_old_one_kept() {
        let mut rng = Lcg(20_261_214);
        let total = 200.0;
        for round in 0..2000_usize {
            let candidates = random_candidates(&mut rng, round, total);

            let init_arena = vec![(u32::MAX, 0), (0, 1)];
            let init_frontier = vec![State {
                node: 1,
                pose: Pose {
                    x: 1.0,
                    y: 2.0,
                    heading: 0.3,
                },
                s: 12.0,
                cost: 5.0,
            }];
            let init_done = Vec::new();
            let init_best = State {
                node: 0,
                pose: Pose {
                    x: 0.0,
                    y: 0.0,
                    heading: 0.0,
                },
                s: 5.0,
                cost: 2.0,
            };

            let mut arena_ref = init_arena.clone();
            let mut frontier_ref = init_frontier.clone();
            let mut done_ref = init_done.clone();
            let mut best_ref = init_best;
            prune_reference(
                candidates.clone(),
                total,
                &mut arena_ref,
                &mut frontier_ref,
                &mut done_ref,
                &mut best_ref,
            );

            let mut arena_new = init_arena;
            let mut frontier_new = init_frontier;
            let mut done_new = init_done;
            let mut best_new = init_best;
            prune(
                candidates,
                total,
                &mut arena_new,
                &mut frontier_new,
                &mut done_new,
                &mut best_new,
            );

            assert_eq!(arena_new, arena_ref, "round {round}: arena mismatch");
            assert_eq!(
                frontier_new.len(),
                frontier_ref.len(),
                "round {round}: frontier len"
            );
            for (i, (a, b)) in frontier_new.iter().zip(&frontier_ref).enumerate() {
                assert!(same_state(a, b), "round {round}: frontier[{i}]");
            }
            assert_eq!(done_new.len(), done_ref.len(), "round {round}: done len");
            for (i, ((sa, ca), (sb, cb))) in done_new.iter().zip(&done_ref).enumerate() {
                assert!(
                    same_state(sa, sb) && ca.to_bits() == cb.to_bits(),
                    "round {round}: done[{i}]"
                );
            }
            assert!(
                same_state(&best_new, &best_ref),
                "round {round}: best_partial"
            );
        }
    }

    /// A gently winding rail line of `length` metres, and the rail's variants.
    fn winding_line(length: f64) -> (Line, Vec<Variant>) {
        let catalog = crate::catalog::testing::synthetic_catalog();
        let pieces = rail_pieces(&catalog, Family::Rail);
        let mut path = vec![(0.0, 0.0)];
        let mut at = 0.0;
        while at < length {
            at += 25.0;
            path.push((60.0 * (at / 400.0).sin(), at));
        }
        (Line::new(&path), variants(&pieces, true))
    }

    fn start_of_winding_line() -> Pose {
        Pose {
            x: 0.0,
            y: 0.0,
            heading: 0.0,
        }
    }

    #[test]
    fn the_sweep_keeps_at_most_its_width_per_bucket_and_reaches_the_end() {
        let (line, vars) = winding_line(1_000.0);
        let swept = search_sweep(
            &line,
            start_of_winding_line(),
            None,
            &vars,
            Pace {
                pull_m: RAIL_GOAL_PULL_M,
                passing: false,
            },
        );
        // a bucket of progress is 5 m; the last one of the line is not worked
        let buckets = usize::try_from(bucket_of(line.length())).unwrap_or(0) + 1;
        assert!(
            swept.states <= SWEEP_WIDTH * buckets,
            "{} states for {buckets} buckets of {SWEEP_WIDTH}",
            swept.states
        );
        let best = swept.found.first().expect("a way");
        let (_, end) = walk(start_of_winding_line(), &elements(best, &vars), &vars);
        let reached = line.nearest((end.x, end.y), 0.0, line.length());
        assert!(
            reached.s >= line.length() - 2.0 * FINISH_M,
            "the sweep ended at {:.1} m of {:.1}",
            reached.s,
            line.length()
        );
    }

    #[test]
    fn the_work_of_the_sweep_grows_with_the_length_not_its_square() {
        let (short, vars) = winding_line(1_000.0);
        let (long, _) = winding_line(2_000.0);
        let a = search_sweep(
            &short,
            start_of_winding_line(),
            None,
            &vars,
            Pace {
                pull_m: RAIL_GOAL_PULL_M,
                passing: false,
            },
        )
        .states;
        let b = search_sweep(
            &long,
            start_of_winding_line(),
            None,
            &vars,
            Pace {
                pull_m: RAIL_GOAL_PULL_M,
                passing: false,
            },
        )
        .states;
        // twice the line: about twice the states, where the beam's four times
        assert!(b < a * 5 / 2, "{a} states for 1 km, {b} for 2 km");
    }

    #[test]
    fn a_line_up_to_the_limit_is_searched_by_the_beam_and_a_longer_one_by_the_sweep() {
        let (line, vars) = winding_line(500.0);
        assert!(line.length() < LINEAR_FROM_M);
        let by_search = search(
            &line,
            start_of_winding_line(),
            None,
            &vars,
            Pace {
                pull_m: RAIL_GOAL_PULL_M,
                passing: false,
            },
        );
        let by_beam = search_beam(
            &line,
            start_of_winding_line(),
            None,
            &vars,
            Pace {
                pull_m: RAIL_GOAL_PULL_M,
                passing: false,
            },
        );
        assert_eq!(by_search.len(), by_beam.len());
        for (x, y) in by_search.iter().zip(&by_beam) {
            assert_eq!(x.moves, y.moves);
            assert_eq!(x.cost.to_bits(), y.cost.to_bits());
        }
    }

    #[test]
    fn a_zigzag_line_costs_the_sweep_no_more_states_per_bucket_than_a_straight_one() {
        // teeth of 4 m by 30 m: the states creep along the line and many of their pieces advance less than a bucket
        let catalog = crate::catalog::testing::synthetic_catalog();
        let vars = variants(&rail_pieces(&catalog, Family::Rail), true);
        let mut path = vec![(0.0, 0.0)];
        for i in 1..=100_u32 {
            let along = f64::from(i) * 4.0;
            path.push((if i % 2 == 0 { 0.0 } else { 30.0 }, along));
        }
        let line = Line::new(&path);
        let swept = search_sweep(
            &line,
            start_of_winding_line(),
            None,
            &vars,
            Pace {
                pull_m: RAIL_GOAL_PULL_M,
                passing: false,
            },
        );
        let buckets = usize::try_from(bucket_of(line.length())).unwrap_or(0) + 1;
        assert!(
            swept.states <= SWEEP_WIDTH * buckets,
            "{} states, {buckets} buckets of {SWEEP_WIDTH} (the line is {:.0} m long)",
            swept.states,
            line.length()
        );
        assert!(!swept.found.is_empty());
    }
}
