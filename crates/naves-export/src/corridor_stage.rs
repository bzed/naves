// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The members of the corridor: the lines of the build that take part in it (spec 4.1).
//!
//! [`members`] turns the road graph, the railways and the water lines of a build into the members the corridor step measures
//! and moves. It only lists them; nothing here changes a line.
//!
//! What is left out is the design's: a railway's trackbed (an abandoned line ranks below the roads and asks for no room,
//! ruling R25) and a railway tunnel ask for no room and bend with nothing. A road tunnel is a member — the corridor holds it
//! whole, as the bridge and tunnel holds do. Waterways drawn as areas are obstacles, not members, and never move.

use std::collections::BTreeMap;

use naves_core::catalog::PieceCatalog;
use naves_core::corridor::{Channel, Kind, Member, WaterClass};
use naves_core::features::{WaterKind, WaterLine};
use naves_core::rail::{RAIL_BED_DOUBLE_M, RAIL_BED_SINGLE_M};
use naves_core::roadnet::{Rails, RoadGraph, Stretch};

/// The members of a build: its railways, then its roads, then its waterways, each in the order of the build. A run is
/// measured along its lower-indexed member, and spec 9 counts metres of track: so the railways come first.
///
/// A road is as wide as its family ([`naves_core::catalog::Family::width_m`]) and as tight in its bends as the catalog's
/// tightest arc for it; a railway's bed is [`RAIL_BED_SINGLE_M`] wide, or [`RAIL_BED_DOUBLE_M`] where `tracks` says the
/// stretch carries two, and it bends as tight as its own set's arc. A waterway's channel is [`Channel::of`] with its class and
/// the raw `width` tag of the way — never [`WaterLine::width`], whose 2, 6 and 10 m defaults are not the channel's (spec 4.3).
///
/// A way whose line leaves the map and comes back is several water lines, and they are named `<way>#<n>` for the n-th of them
/// in order: one id each, so that a report can tell them apart.
///
/// `water_free` says whether the water may be moved at all: it is `false` until the water stage exists (spec 8), and then a
/// water member is measured but never moved.
#[must_use]
pub fn members(
    graph: &RoadGraph,
    rails: &Rails,
    water: &[WaterLine],
    catalog: &PieceCatalog,
    tracks: &dyn Fn(&Stretch) -> u8,
    water_free: bool,
) -> Vec<Member> {
    let mut out: Vec<Member> =
        Vec::with_capacity(graph.stretches.len() + rails.stretches.len() + water.len());
    let mut roads: Vec<Member> = Vec::with_capacity(graph.stretches.len());
    for stretch in &graph.stretches {
        let min_radius_m = catalog
            .tightest_arc(stretch.family)
            .unwrap_or(f64::INFINITY);
        roads.push(Member::road(
            &stretch.id,
            stretch.points.clone(),
            [stretch.start, stretch.end],
            stretch.family.width_m(),
            min_radius_m,
        ));
    }
    for stretch in &rails.stretches {
        // an abandoned line asks for no room and a tunnel is under the ground: neither bends with the corridor
        if stretch.path || stretch.tunnel || !stretch.family.is_rail() {
            continue;
        }
        let bed_m = if tracks(stretch) >= 2 {
            RAIL_BED_DOUBLE_M
        } else {
            RAIL_BED_SINGLE_M
        };
        let min_radius_m = naves_core::railwiden::min_rail_radius(catalog, stretch.family)
            .or_else(|| catalog.tightest_arc(stretch.family))
            .unwrap_or(f64::INFINITY);
        out.push(Member::rail(
            &stretch.id,
            stretch.points.clone(),
            [stretch.start, stretch.end],
            bed_m,
            min_radius_m,
        ));
    }
    let mut pieces: BTreeMap<i64, usize> = BTreeMap::new();
    out.extend(roads);
    for line in water {
        let class = class_of(line);
        let n = pieces.entry(line.way).or_insert(0);
        let id = format!("{}#{n}", line.way);
        *n += 1;
        let mut member = Member::water(
            &id,
            line.points.clone(),
            [naves_core::roadnet::NO_NODE; 2],
            Channel::of(class, line.width_m),
            class,
        );
        member.free = water_free;
        out.push(member);
    }
    out
}

/// The cross-section class of a water line (spec 4.3): a river and a canal are a river, a stream is a stream unless it is
/// marked `intermittent`, and a ditch, a drain and an intermittent stream are a creek.
#[must_use]
pub fn class_of(line: &WaterLine) -> WaterClass {
    match line.kind {
        WaterKind::River | WaterKind::Canal => WaterClass::River,
        WaterKind::Stream if line.intermittent => WaterClass::Creek,
        WaterKind::Stream => WaterClass::Stream,
        WaterKind::Ditch | WaterKind::Drain => WaterClass::Creek,
    }
}

/// What a member of the build is: `road`, `rail` or `water`, for the lines of a report.
#[must_use]
pub fn kind_name(member: &Member) -> &'static str {
    match member.kind {
        Kind::Road => "road",
        Kind::Rail => "rail",
        Kind::Water => "water",
    }
}
