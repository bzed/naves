// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How well the placed pieces follow the lines of their roads: a fit may close its end exactly and still leave its
//! line on the way there. This is for comparing builds; no finding is made of it.

use std::collections::BTreeMap;

use crate::flat::segment_distance;
use crate::roadnet::{RoadGraph, polyline_length, through_arms};
use crate::roadplace::{PlacedKind, PlacedNetwork, piece_middle};

type Point = (f64, f64);
/// The axis of a placed object and half its width.
type Axis = (Point, Point, f64);

/// The distance between two samples along a line, in metres.
const STEP_M: f64 = 1.0;
/// The side of a cell of the grid the placed objects are looked up in, in metres.
const CELL_M: f64 = 25.0;

/// A straight or an arc and how far it lies from the line of its road.
#[derive(Debug, Clone, PartialEq)]
pub struct PieceOffLine {
    /// The stretch it belongs to.
    pub stretch: String,
    /// The part of the piece that is furthest off: one of its ends or its middle.
    pub at: Point,
    /// How far that is from the line, in metres.
    pub off_m: f64,
}

/// A part of a line with no road on it.
#[derive(Debug, Clone, PartialEq)]
pub struct BareLine {
    /// The stretch whose line it is.
    pub stretch: String,
    /// The middle of the part.
    pub at: Point,
    /// Its length in metres.
    pub length_m: f64,
}

/// What [`measure`] found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LineFit {
    /// Every straight and arc with its distance, in the order they were placed.
    pub pieces: Vec<PieceOffLine>,
    /// The parts of the lines without a road, in the order of the stretches.
    pub bare: Vec<BareLine>,
}

impl LineFit {
    /// The number of pieces more than `limit` metres off their line.
    #[must_use]
    pub fn off_by(&self, limit: f64) -> usize {
        self.pieces.iter().filter(|p| p.off_m > limit).count()
    }

    /// The metres of line without a road.
    #[must_use]
    pub fn bare_m(&self) -> f64 {
        self.bare.iter().map(|b| b.length_m).sum()
    }
}

/// Measures the roads of `net` against the lines of `graph` they were placed on.
///
/// The line of a piece is that of its stretch and of its through road as far as the piece is long before and after it,
/// since a piece may reach over the end of its stretch, and over several short ones. A part of a line is bare where no
/// placed object (of any road: a crossing is covered by the road that runs on) has its axis within half its own width.
/// Tunnels have no pieces and are left out.
#[must_use]
pub fn measure(net: &PlacedNetwork, graph: &RoadGraph) -> LineFit {
    LineFit {
        pieces: pieces_off(net, graph),
        bare: bare_lines(net, graph),
    }
}

fn pieces_off(net: &PlacedNetwork, graph: &RoadGraph) -> Vec<PieceOffLine> {
    let index: BTreeMap<&str, usize> = graph
        .stretches
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    let goes_on = through_arms(graph);
    let mut found = Vec::new();
    for road in net.roads.iter().filter(|r| r.kind == PlacedKind::Piece) {
        let Some(&own) = index.get(road.slot.stretch.as_str()) else {
            continue;
        };
        let (a, b) = ((road.start.x, road.start.y), (road.end.x, road.end.y));
        let middle = piece_middle(&road.start, &road.end);
        let length = polyline_length(&[a, middle, b]);
        let lines: Vec<&[Point]> = [true, false]
            .into_iter()
            .flat_map(|at_start| beyond(graph, &goes_on, (own, at_start), length))
            .chain([own])
            .filter_map(|s| graph.stretches.get(s))
            .map(|s| s.points.as_slice())
            .collect();
        let furthest = [a, middle, b]
            .into_iter()
            .map(|p| {
                let off = lines
                    .iter()
                    .map(|line| distance(line, p))
                    .fold(f64::INFINITY, f64::min);
                (off, p)
            })
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((off_m, at)) = furthest.filter(|(off, _)| off.is_finite()) {
            found.push(PieceOffLine {
                stretch: road.slot.stretch.clone(),
                at,
                off_m,
            });
        }
    }
    found
}

/// The stretches that go on from `from`, an end of a stretch (`true` for its start), along its through road, until they
/// are `length` metres long together or, on a closed road, back at the stretch.
fn beyond(
    graph: &RoadGraph,
    goes_on: &BTreeMap<(usize, bool), (usize, bool)>,
    from: (usize, bool),
    length: f64,
) -> Vec<usize> {
    let mut found = Vec::new();
    let mut reached = 0.0;
    let mut end = from;
    while reached < length
        && let Some(&(stretch, at_start)) = goes_on.get(&end)
        && stretch != from.0
    {
        found.push(stretch);
        reached += graph
            .stretches
            .get(stretch)
            .map_or(0.0, |s| polyline_length(&s.points));
        end = (stretch, !at_start);
    }
    found
}

fn distance(line: &[Point], p: Point) -> f64 {
    line.iter()
        .zip(line.iter().skip(1))
        .map(|(a, b)| segment_distance(p, *a, *b))
        .fold(f64::INFINITY, f64::min)
}

#[expect(clippy::cast_possible_truncation, reason = "a cell of a map")]
fn cell(p: Point) -> (i64, i64) {
    ((p.0 / CELL_M).floor() as i64, (p.1 / CELL_M).floor() as i64)
}

fn bare_lines(net: &PlacedNetwork, graph: &RoadGraph) -> Vec<BareLine> {
    // the axes of the objects by every cell they come near
    let mut grid: BTreeMap<(i64, i64), Vec<Axis>> = BTreeMap::new();
    for road in &net.roads {
        let (a, b) = ((road.start.x, road.start.y), (road.end.x, road.end.y));
        let reach = road.width / 2.0;
        let (low, high) = (
            cell((a.0.min(b.0) - reach, a.1.min(b.1) - reach)),
            cell((a.0.max(b.0) + reach, a.1.max(b.1) + reach)),
        );
        for x in low.0..=high.0 {
            for y in low.1..=high.1 {
                grid.entry((x, y)).or_default().push((a, b, reach));
            }
        }
    }
    let covered = |p: Point| {
        grid.get(&cell(p))
            .into_iter()
            .flatten()
            .any(|(a, b, reach)| segment_distance(p, *a, *b) <= *reach)
    };
    let mut found = Vec::new();
    for stretch in graph.stretches.iter().filter(|s| !s.tunnel) {
        // each sample stands for the same part of its segment
        let mut run: Vec<(Point, f64)> = Vec::new();
        let mut close = |run: &mut Vec<(Point, f64)>| {
            if let Some((at, _)) = run.get(run.len() / 2) {
                found.push(BareLine {
                    stretch: stretch.id.clone(),
                    at: *at,
                    length_m: run.iter().map(|r| r.1).sum(),
                });
            }
            run.clear();
        };
        for (a, b) in stretch.points.iter().zip(stretch.points.iter().skip(1)) {
            let length = (b.0 - a.0).hypot(b.1 - a.1);
            let count = (length / STEP_M).ceil().max(1.0);
            let mut i = 0.5;
            while i < count {
                let t = i / count;
                let p = (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1));
                if covered(p) {
                    close(&mut run);
                } else {
                    run.push((p, length / count));
                }
                i += 1.0;
            }
        }
        close(&mut run);
    }
    found
}
