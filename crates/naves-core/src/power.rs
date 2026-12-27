// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Power lines: poles and wires of the game's models, placed on the map from OpenStreetMap lines (design 5).

pub mod clearance;
pub mod edits;
mod findings;
pub mod lines;
pub mod models;
pub mod poles;
pub mod wires;

use naves_formats::osm::OsmData;

use crate::heightmap::MapGeo;
use crate::objects::PinnedEdit;
use crate::surround::Surroundings;
use crate::validate::Violation;
use clearance::{DeckSurface, Under, fix_heights};
use edits::{EditedPower, apply_power_edits};
use lines::power_lines;
use poles::{PoleGround, PowerNet, place_poles};
use wires::{WirePiece, net_wires};

/// Whether the power line stage runs in a build. Off until the maintainer has seen it in the game (design 5.1).
pub const POWER_ENABLED: bool = false;

/// The preset of the ids of poles and wires (`power/...`).
pub const POWER_PRESET: &str = "power";

/// The class of a line, which decides the models and the span rules (design 5.2, 5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LineClass {
    /// A `minor_line`: wooden poles, one piece per span up to 126 m.
    Minor,
    /// A `line` of high voltage: one piece up to 100 m, a chain on a curve beyond.
    High,
}

/// What the stage reads.
#[derive(Debug, Clone, Copy)]
pub struct PowerInput<'a> {
    /// The OpenStreetMap data.
    pub osm: &'a OsmData,
    /// The projection of the map.
    pub frame: &'a MapGeo,
    /// What is built, and the final terrain.
    pub ground: PoleGround<'a>,
    /// What the user placed or replaced, as [`KeepKind::PlacedModel`] rings: wires over one of them are reported.
    /// The build's own road pieces, junctions, bridges and pipes are not among them (`ground` keeps the poles off
    /// those).
    ///
    /// [`KeepKind::PlacedModel`]: crate::surround::KeepKind::PlacedModel
    pub placed: &'a Surroundings,
    /// The tops of the bridge decks.
    pub decks: &'a [DeckSurface],
    /// The roofs of the buildings that stand: a wire keeps a metre above the highest top under it, where that is more
    /// than the ground, a road or a rail bed there asks. Empty while there are no buildings.
    pub roofs: &'a [DeckSurface],
    /// The user's edits of objects; those of other presets are not looked at.
    pub edits: &'a [PinnedEdit],
}

/// The numbers of the stage, the `power` section of `build/report.json`.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize)]
pub struct PowerReport {
    /// The length of all spans, in map metres.
    pub length_m: f64,
    /// The poles and towers that stand.
    pub poles: usize,
    /// Those added to divide a span or to hold wires up.
    pub added: usize,
    /// Those that do not stand where their line has them.
    pub moved: usize,
    /// The poles the lines asked for that were not placed; deleted ones are not counted.
    pub dropped: usize,
    /// The wire pieces.
    pub wires: usize,
    /// The spans that get no wires.
    pub spans_without_wires: usize,
    /// The places where a line is interrupted.
    pub interruptions: usize,
}

/// What the stage built.
#[derive(Debug, Clone, PartialEq)]
pub struct PowerBuilt {
    /// The poles and spans.
    pub net: PowerNet,
    /// The wires, in the order of the spans.
    pub wires: Vec<WirePiece>,
    /// What became of the edits.
    pub edited: EditedPower,
    /// The findings, sorted.
    pub violations: Vec<Violation>,
    /// The numbers.
    pub report: PowerReport,
}

/// Builds the power lines in one pass: the lines of OpenStreetMap, their poles, the heights under the wires, the
/// user's edits, the wires and the findings.
#[must_use]
pub fn build(input: &PowerInput<'_>) -> PowerBuilt {
    let lines = power_lines(input.osm, input.frame);
    let mut net = place_poles(&lines, &input.ground);
    let under = Under::new(&input.ground, input.decks).with_roofs(input.roofs);
    fix_heights(&mut net, &input.ground, &under);
    let edited = apply_power_edits(&mut net, input.edits, input.ground.heightmap);
    let wires = net_wires(&net);
    let violations = findings::findings(&net, &under, input.placed, input.ground.heightmap);
    let report = PowerReport {
        length_m: net
            .spans
            .iter()
            .filter_map(|s| net.poles.get(s.from.0).zip(net.poles.get(s.to.0)))
            .fold(0.0, |sum, (a, b)| {
                sum + (b.at.0 - a.at.0).hypot(b.at.1 - a.at.1)
            }),
        poles: net.poles.len(),
        added: net.poles.iter().filter(|p| p.added).count(),
        moved: net.poles.iter().filter(|p| p.moved).count(),
        dropped: net.dropped,
        wires: wires.len(),
        spans_without_wires: net.spans.iter().filter(|s| !s.wired).count(),
        interruptions: violations
            .iter()
            .filter(|v| v.rule == crate::validate::Rule::PowerLineInterrupted)
            .count(),
    };
    PowerBuilt {
        net,
        wires,
        edited,
        violations,
        report,
    }
}
