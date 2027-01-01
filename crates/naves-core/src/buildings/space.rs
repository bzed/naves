// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The room for buildings (design 6.7): what is on the map and how far a wall keeps from it. Lengths are map metres.
//!
//! # What is kept from
//!
//! [`Space::new`] reads the shapes of [`Surroundings::kept`]: road strips (a main road is one that lies on a
//! [`BuiltLine::main`]), the beds of the railways, the decks of bridges (a ring is a road's, a strip a railway's),
//! water (the beds of streams, dry or not, the water of the sheets, lakes and river areas, and the strips of the
//! OpenStreetMap waterways where no water stage drew them), lots and placed models. Outlines of buildings of
//! OpenStreetMap are not read (they are what is being placed), nor are paths, power lines, ski pistes, cutlines,
//! aeroways and forest things. [`Space::take`] adds the buildings placed so far and the ground in front of their
//! doors.
//!
//! The road as a line that a building is not moved across is every road strip and every road [`BuiltLine::built`], so
//! also the bridges. [`Space::crosses_road`] answers for all of them, [`Space::crosses_main_road`] for the main ones
//! alone: the placement lets a building across a small road only, and a landmark across a main one as well.

use std::collections::{BTreeMap, BTreeSet};

use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{AABB, RTree};

use super::spread::OVERLAP_M2;
use crate::flat::{LIMIT, Point, Rect, dot, overlap_area, push, segment_distance};
use crate::surround::{KeepKind, LineKind, Outline, Surroundings, ring_contains, ring_holds};

/// What a wall keeps a distance from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Obstacle {
    /// A road that is not a main road.
    SmallRoad,
    /// A motorway, trunk, primary or secondary road.
    MainRoad,
    /// The bed of a railway.
    RailBed,
    /// A stream, river or lake, dry or not.
    Water,
    /// A lot.
    Lot,
    /// Another building.
    Building,
    /// A model the user placed, and every other object of the world with an outline.
    PlacedModel,
    /// The ground in front of an entrance.
    Entrance,
}

impl Obstacle {
    /// How far a wall keeps from its edge. Row houses among themselves keep nothing from each other.
    #[must_use]
    pub const fn distance_m(self) -> f64 {
        match self {
            Self::SmallRoad => 1.5,
            Self::MainRoad | Self::Water => 3.0,
            Self::RailBed => 6.0,
            Self::Lot | Self::PlacedModel => 1.0,
            Self::Building => 4.0,
            Self::Entrance => 0.0,
        }
    }
}

/// The largest of all distances: how far around a rectangle there is anything to look at.
pub(super) const REACH_M: f64 = 6.0;
/// Pushes whose directions are closer than this (the cosine) are of one obstacle and count once: a road piece, its
/// outline as a model and the joint with the next piece push the same way.
const SAME_WAY: f64 = 0.9;
/// A road strip whose segment lies this close to a main road is one.
const ON_MAIN_M: f64 = 0.2;

#[derive(Debug, Clone)]
enum Part {
    /// A line with a half width.
    Segment {
        a: Point,
        b: Point,
        half: f64,
        kind: Obstacle,
    },
    /// An edge of the ring of this number.
    Edge { a: Point, b: Point, ring: usize },
    /// The ring of this number, for what is inside it.
    Ring(usize),
    /// A building, or the ground in front of a door.
    Block {
        rect: Rect,
        kind: Obstacle,
        row_house: bool,
    },
    /// The centre line of a road, whether it is a main one, and whether it is of the line as built and not of one of the
    /// pieces that were laid along it.
    Centre {
        a: Point,
        b: Point,
        main: bool,
        whole: bool,
    },
}

#[derive(Debug, Clone)]
struct Ring {
    kind: Obstacle,
    outer: Vec<Point>,
    holes: Vec<Vec<Point>>,
}

type Indexed = GeomWithData<Rectangle<[f64; 2]>, usize>;

/// What is on the map, with a tree over it. See the module.
#[derive(Debug, Clone)]
pub struct Space {
    parts: Vec<Part>,
    rings: Vec<Ring>,
    tree: RTree<Indexed>,
    map_m: f64,
}

/// A push of an obstacle on a rectangle: by how much it has to move, the unit direction and what pushes.
pub(super) type Push = (f64, Point, Obstacle);

fn usable(p: Point) -> bool {
    p.0.abs() <= LIMIT && p.1.abs() <= LIMIT
}

/// The box of a usable rectangle, grown by `by`.
fn envelope(rect: &Rect, by: f64) -> Option<([f64; 2], [f64; 2])> {
    let numbers = [rect.along.0, rect.along.1, rect.half.0, rect.half.1];
    if !(usable(rect.centre) && numbers.iter().all(|v| v.abs() <= LIMIT)) {
        return None;
    }
    let corners = rect.corners();
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for c in corners {
        low = [low[0].min(c.0 - by), low[1].min(c.1 - by)];
        high = [high[0].max(c.0 + by), high[1].max(c.1 + by)];
    }
    Some((low, high))
}

fn boxed(points: &[Point], by: f64) -> Rectangle<[f64; 2]> {
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for p in points {
        low = [low[0].min(p.0 - by), low[1].min(p.1 - by)];
        high = [high[0].max(p.0 + by), high[1].max(p.1 + by)];
    }
    Rectangle::from_corners(low, high)
}

/// The segment as a rectangle without a width.
pub(super) fn line_rect(a: Point, b: Point) -> Rect {
    let way = (b.0 - a.0, b.1 - a.1);
    let length = way.0.hypot(way.1);
    Rect {
        centre: (a.0.midpoint(b.0), a.1.midpoint(b.1)),
        along: if length > 0.0 {
            (way.0 / length, way.1 / length)
        } else {
            (1.0, 0.0)
        },
        half: (length / 2.0, 0.0),
    }
}

/// Half the length of the shadow of `rect` on the unit vector `axis`.
pub(super) fn radius(rect: &Rect, axis: Point) -> f64 {
    let length = rect.along.0.hypot(rect.along.1);
    let along = if length > 0.0 {
        (rect.along.0 / length, rect.along.1 / length)
    } else {
        (1.0, 0.0)
    };
    rect.half.0.max(0.0) * dot(along, axis).abs()
        + rect.half.1.max(0.0) * dot((-along.1, along.0), axis).abs()
}

/// The segments of a line: each pair of neighbours, and the point alone for a line of one.
fn segments(line: &[Point]) -> Vec<(Point, Point)> {
    let pairs: Vec<(Point, Point)> = match line {
        [only] => vec![(*only, *only)],
        _ => line
            .iter()
            .copied()
            .zip(line.iter().copied().skip(1))
            .collect(),
    };
    pairs
        .into_iter()
        .filter(|&(a, b)| usable(a) && usable(b))
        .collect()
}

/// The edges of a closed ring.
fn edges(ring: &[Point]) -> Vec<(Point, Point)> {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
        .filter(|&(a, b)| usable(a) && usable(b) && a != b)
        .collect()
}

impl Ring {
    fn holds(&self, p: Point) -> bool {
        ring_holds(&self.outer, &self.holes, p)
    }

    /// The way out for a rectangle whose middle is inside.
    fn out(&self, rect: &Rect) -> Option<(f64, Point)> {
        let c = rect.centre;
        let nearest = std::iter::once(&self.outer)
            .chain(&self.holes)
            .flat_map(|ring| edges(ring))
            .map(|(a, b)| {
                let way = (b.0 - a.0, b.1 - a.1);
                let at = (dot((c.0 - a.0, c.1 - a.1), way) / dot(way, way)).clamp(0.0, 1.0);
                let on = (a.0 + at * way.0, a.1 + at * way.1);
                (segment_distance(c, a, b), on, (-way.1, way.0))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let (distance, on, normal) = nearest;
        let way = if distance > 1e-9 {
            (on.0 - c.0, on.1 - c.1)
        } else {
            normal
        };
        let length = way.0.hypot(way.1);
        let dir = (way.0 / length, way.1 / length);
        Some((distance + radius(rect, dir) + self.kind.distance_m(), dir))
    }
}

impl Space {
    /// The room on a map of `map_size_m` a side with `around` on it.
    #[must_use]
    pub fn new(around: &Surroundings, map_size_m: f64) -> Space {
        let main_lines: Vec<(Point, Point)> = around
            .lines
            .iter()
            .filter(|l| l.kind == LineKind::Road && l.main)
            .flat_map(|l| &l.built)
            .flat_map(|run| segments(run))
            .collect();
        let main: RTree<Indexed> = RTree::bulk_load(
            main_lines
                .iter()
                .enumerate()
                .map(|(i, &(a, b))| GeomWithData::new(boxed(&[a, b], 0.0), i))
                .collect(),
        );
        let is_main = |p: Point| {
            let area = AABB::from_corners(
                [p.0 - ON_MAIN_M, p.1 - ON_MAIN_M],
                [p.0 + ON_MAIN_M, p.1 + ON_MAIN_M],
            );
            main.locate_in_envelope_intersecting(area).any(|found| {
                main_lines
                    .get(found.data)
                    .is_some_and(|&(a, b)| segment_distance(p, a, b) <= ON_MAIN_M)
            })
        };
        let mut space = Space {
            parts: Vec::new(),
            rings: Vec::new(),
            tree: RTree::new(),
            map_m: map_size_m,
        };
        let mut found: Vec<Indexed> = Vec::new();
        for shape in &around.kept {
            let ring = matches!(shape.outline, Outline::Ring { .. });
            let kind = match shape.kind {
                KeepKind::Road => Obstacle::SmallRoad,
                KeepKind::Deck if ring => Obstacle::SmallRoad,
                KeepKind::RailBed | KeepKind::Deck => Obstacle::RailBed,
                KeepKind::WaterBank => Obstacle::Water,
                KeepKind::Lot => Obstacle::Lot,
                KeepKind::PlacedModel => Obstacle::PlacedModel,
                // everything else is no obstacle for a building: a path, a piste, a place a plant may stand, and the
                // ground in front of a door, which every building keeps for its own entrances
                _ => continue,
            };
            match &shape.outline {
                Outline::Strip { line, half_m } if half_m.is_finite() && *half_m >= 0.0 => {
                    let road = shape.kind == KeepKind::Road;
                    for (a, b) in segments(line) {
                        let on_main = road && is_main((a.0.midpoint(b.0), a.1.midpoint(b.1)));
                        let kind = if on_main { Obstacle::MainRoad } else { kind };
                        let part = Part::Segment {
                            a,
                            b,
                            half: *half_m,
                            kind,
                        };
                        space.add(&mut found, part, boxed(&[a, b], *half_m));
                        if road {
                            let centre = Part::Centre {
                                a,
                                b,
                                main: on_main,
                                whole: false,
                            };
                            space.add(&mut found, centre, boxed(&[a, b], 0.0));
                        }
                    }
                }
                Outline::Strip { .. } => {}
                Outline::Ring { outer, holes } => {
                    // a deck over a main road keeps as far as the road
                    let under_main = shape.kind == KeepKind::Deck
                        && main_lines.iter().any(|&(a, b)| {
                            ring_contains(outer, (a.0.midpoint(b.0), a.1.midpoint(b.1)))
                        });
                    let kind = if under_main { Obstacle::MainRoad } else { kind };
                    space.add_ring(&mut found, kind, outer, holes);
                }
            }
        }
        // the roads as built, also the bridges, which keep no strip
        let roads = around.lines.iter().filter(|l| l.kind == LineKind::Road);
        for (a, b, main) in roads.flat_map(|l| {
            l.built
                .iter()
                .flat_map(|run| segments(run))
                .map(|(a, b)| (a, b, l.main))
        }) {
            let centre = Part::Centre {
                a,
                b,
                main,
                whole: true,
            };
            space.add(&mut found, centre, boxed(&[a, b], 0.0));
        }
        space.tree = RTree::bulk_load(found);
        space
    }

    /// Puts a part into the list and its box into `found`, for the tree.
    fn add(&mut self, found: &mut Vec<Indexed>, part: Part, area: Rectangle<[f64; 2]>) {
        found.push(GeomWithData::new(area, self.parts.len()));
        self.parts.push(part);
    }

    fn add_ring(
        &mut self,
        found: &mut Vec<Indexed>,
        kind: Obstacle,
        outer: &[Point],
        holes: &[Vec<Point>],
    ) {
        let outer: Vec<Point> = outer.iter().copied().filter(|&p| usable(p)).collect();
        if outer.is_empty() {
            return;
        }
        let ring = self.rings.len();
        for (a, b) in std::iter::once(&outer[..])
            .chain(holes.iter().map(Vec::as_slice))
            .flat_map(edges)
        {
            self.add(found, Part::Edge { a, b, ring }, boxed(&[a, b], 0.0));
        }
        self.add(found, Part::Ring(ring), boxed(&outer, 0.0));
        self.rings.push(Ring {
            kind,
            outer,
            holes: holes.to_vec(),
        });
    }

    /// Takes the room of a building: its rectangle and, without a distance, the ground in front of its entrances.
    /// A rectangle that is no numbers is left out.
    pub fn take(&mut self, rect: Rect, entrances: &[Rect], row_house: bool) {
        let fronts = entrances.iter().map(|&r| (r, Obstacle::Entrance));
        for (rect, kind) in std::iter::once((rect, Obstacle::Building)).chain(fronts) {
            let Some((low, high)) = envelope(&rect, 0.0) else {
                continue;
            };
            let area = Rectangle::from_corners(low, high);
            self.tree.insert(GeomWithData::new(area, self.parts.len()));
            self.parts.push(Part::Block {
                rect,
                kind,
                row_house,
            });
        }
    }

    /// The pushes of what is nearer to `rect` than its distance, empty where it is free: by how much it has to move
    /// and in which direction. Pushes of one direction count once, with the largest. The part of the rectangle off
    /// the map is a push back in. A rectangle that is no numbers has none.
    #[must_use]
    pub fn conflicts(&self, rect: &Rect, row_house: bool) -> Vec<(f64, Point)> {
        self.pushes(rect, row_house, &self.near(rect))
            .into_iter()
            .map(|(amount, dir, _)| (amount, dir))
            .collect()
    }

    /// What is nearer to `rect` than its distance, to tell why it has no room.
    #[must_use]
    pub fn blockers(&self, rect: &Rect, row_house: bool) -> BTreeSet<Obstacle> {
        self.raw(rect, row_house, &self.near(rect))
            .into_iter()
            .map(|(_, _, kind)| kind)
            .collect()
    }

    /// What is nearer to `rect` than its distance, by how much it has to move and what kind, one for each kind and
    /// direction. The check of the placed buildings asks this, to allow what the placement leaves itself.
    #[must_use]
    pub fn bumps(&self, rect: &Rect, row_house: bool) -> Vec<(f64, Obstacle)> {
        self.raw(rect, row_house, &self.near(rect))
            .into_iter()
            .map(|(amount, _, kind)| (amount, kind))
            .collect()
    }

    /// Whether `rect` stands in a building of ours, by the measure of [`super::stage::check_built`]. Two buildings may
    /// touch, they may not overlap.
    #[must_use]
    pub fn overlaps_a_building(&self, rect: &Rect) -> bool {
        self.near(rect).into_iter().any(|i| {
            matches!(
                self.parts.get(i),
                Some(Part::Block {
                    rect: other,
                    kind: Obstacle::Building,
                    ..
                }) if overlap_area(rect, other) > OVERLAP_M2
            )
        })
    }

    /// Whether `rect` meets a building of ours: the ground before an entrance keeps clear of one, also of a building
    /// that stands where no row of this side placed it.
    #[must_use]
    pub fn on_a_building(&self, rect: &Rect) -> bool {
        self.near(rect).into_iter().any(|i| {
            matches!(
                self.parts.get(i),
                Some(Part::Block {
                    rect: other,
                    kind: Obstacle::Building,
                    ..
                }) if push(rect, other, 0.0).is_some()
            )
        })
    }

    /// The segments of the centre lines of the roads as built in the box, in their order.
    pub(super) fn road_lines(&self, low: [f64; 2], high: [f64; 2]) -> Vec<(Point, Point)> {
        self.within(low, high)
            .into_iter()
            .filter_map(|i| match self.parts.get(i) {
                Some(&Part::Centre {
                    a, b, whole: true, ..
                }) => Some((a, b)),
                _ => None,
            })
            .collect()
    }

    /// Whether the move from `from` to `to` goes over the centre line of a road, from one side of it to the other.
    #[must_use]
    pub fn crosses_road(&self, from: Point, to: Point) -> bool {
        self.crosses(from, to, |_| true)
    }

    /// Whether the move from `from` to `to` goes over the centre line of a **main** road, from one side of it to the
    /// other. Asked where a building may go across a small road but over no main one; a landmark is the exception its
    /// caller makes, not this.
    #[must_use]
    pub fn crosses_main_road(&self, from: Point, to: Point) -> bool {
        self.crosses(from, to, |main| main)
    }

    /// Whether the move from `from` to `to` goes over the centre line of a road that `wanted` takes, from one side of
    /// it to the other.
    fn crosses(&self, from: Point, to: Point, wanted: impl Fn(bool) -> bool) -> bool {
        if !(usable(from) && usable(to)) {
            return false;
        }
        let area = AABB::from_corners(
            [from.0.min(to.0), from.1.min(to.1)],
            [from.0.max(to.0), from.1.max(to.1)],
        );
        let side =
            |a: Point, b: Point, p: Point| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        self.tree
            .locate_in_envelope_intersecting(area)
            .any(|found| {
                let Some(&Part::Centre { a, b, main, .. }) = self.parts.get(found.data) else {
                    return false;
                };
                wanted(main)
                    && side(a, b, from) * side(a, b, to) < 0.0
                    && side(from, to, a) * side(from, to, b) <= 0.0
            })
    }

    /// The numbers of the parts that may push `rect`, in their order.
    fn near(&self, rect: &Rect) -> Vec<usize> {
        let Some((low, high)) = envelope(rect, REACH_M) else {
            return Vec::new();
        };
        self.within(low, high)
    }

    /// The numbers of the parts in the box, in their order.
    pub(super) fn within(&self, low: [f64; 2], high: [f64; 2]) -> Vec<usize> {
        if !low.iter().chain(&high).all(|v| v.is_finite()) {
            return Vec::new();
        }
        let area = AABB::from_corners(low, high);
        let mut found: Vec<usize> = self
            .tree
            .locate_in_envelope_intersecting(area)
            .map(|f| f.data)
            .collect();
        found.sort_unstable();
        found
    }

    /// The pushes of the parts `of` and of the edge of the map.
    pub(super) fn pushes(&self, rect: &Rect, row_house: bool, of: &[usize]) -> Vec<Push> {
        let Some((low, high)) = envelope(rect, 0.0) else {
            return Vec::new();
        };
        let mut merged: Vec<Push> = Vec::new();
        for (amount, dir, kind) in self.raw(rect, row_house, of) {
            match merged.iter_mut().find(|m| dot(m.1, dir) > SAME_WAY) {
                Some(same) if same.0 < amount => *same = (amount, dir, kind),
                Some(_) => {}
                None => merged.push((amount, dir, kind)),
            }
        }
        // off the map: back in. The kind is of no account there.
        for (axis, (low, high)) in low.into_iter().zip(high).enumerate() {
            let unit = if axis == 0 { (1.0, 0.0) } else { (0.0, 1.0) };
            if low < 0.0 {
                merged.push((-low, unit, Obstacle::Building));
            }
            if high > self.map_m {
                merged.push((high - self.map_m, (-unit.0, -unit.1), Obstacle::Building));
            }
        }
        merged
    }

    /// The pushes of the parts `of`, one for each part and ring, not merged.
    fn raw(&self, rect: &Rect, row_house: bool, of: &[usize]) -> Vec<Push> {
        let Some((low, high)) = envelope(rect, REACH_M) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        let mut rings: BTreeMap<usize, (f64, Point)> = BTreeMap::new();
        let near = |a: Point, b: Point, half: f64| {
            a.0.min(b.0) - half <= high[0]
                && a.0.max(b.0) + half >= low[0]
                && a.1.min(b.1) - half <= high[1]
                && a.1.max(b.1) + half >= low[1]
        };
        for part in of.iter().filter_map(|&i| self.parts.get(i)) {
            match *part {
                Part::Segment { a, b, half, kind } => {
                    if near(a, b, half)
                        && let Some((amount, dir)) =
                            push(rect, &line_rect(a, b), kind.distance_m() + half)
                    {
                        found.push((amount, dir, kind));
                    }
                }
                Part::Edge { a, b, ring } => {
                    if near(a, b, 0.0)
                        && let Some(ring_of) = self.rings.get(ring)
                        && let Some((amount, dir)) =
                            push(rect, &line_rect(a, b), ring_of.kind.distance_m())
                        && rings.get(&ring).is_none_or(|old| old.0 < amount)
                    {
                        rings.insert(ring, (amount, dir));
                    }
                }
                // added after the edges of its ring, so the way out replaces their pushes
                Part::Ring(ring) => {
                    if let Some(ring_of) = self.rings.get(ring)
                        && ring_of.holds(rect.centre)
                        && let Some(out) = ring_of.out(rect)
                    {
                        rings.insert(ring, out);
                    }
                }
                Part::Block {
                    rect: other,
                    kind,
                    row_house: other_row,
                } => {
                    let gap = if kind == Obstacle::Building && row_house && other_row {
                        0.0
                    } else {
                        kind.distance_m()
                    };
                    if let Some((amount, dir)) = push(rect, &other, gap) {
                        found.push((amount, dir, kind));
                    }
                }
                Part::Centre { .. } => {}
            }
        }
        found.extend(rings.into_iter().filter_map(|(ring, (amount, dir))| {
            self.rings.get(ring).map(|r| (amount, dir, r.kind))
        }));
        found
    }

    /// Whether nothing is on `rect` and it is on the map: no distances.
    pub(super) fn clear(&self, rect: &Rect) -> bool {
        let Some((low, high)) = envelope(rect, 0.0) else {
            return false;
        };
        if low[0] < 0.0 || low[1] < 0.0 || high[0] > self.map_m || high[1] > self.map_m {
            return false;
        }
        self.within(low, high)
            .into_iter()
            .filter_map(|i| self.parts.get(i))
            .all(|part| match *part {
                Part::Segment { a, b, half, .. } => push(rect, &line_rect(a, b), half).is_none(),
                Part::Edge { a, b, .. } => push(rect, &line_rect(a, b), 0.0).is_none(),
                Part::Ring(ring) => !self.rings.get(ring).is_some_and(|r| r.holds(rect.centre)),
                Part::Block { rect: other, .. } => push(rect, &other, 0.0).is_none(),
                Part::Centre { .. } => true,
            })
    }
}
