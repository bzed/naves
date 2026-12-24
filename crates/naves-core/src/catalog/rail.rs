// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rail models of the game as catalog pieces: what each model is, its length and turn, and where its ends are.
//!
//! Everything here comes from the measurements of `docs/formats/rail-water-objects.md`:
//!
//! - **Ends** are the memory points `map1` and `map2` (`map3` on a turnout), not `lb`, `pb`, `le`, `pe`. Only their
//!   x and z are used; their height is not one reference, not even within one piece. A model without them gets
//!   its ends from its bounding box and the length in its name (the documented fallback).
//! - **Hands are not mirrors:** every piece uses its own points. The one exception is the stored `map3` of
//!   `Rail_TrackE_TurnOutR`, which is wrong in the model (the doc, section 3): its x is mirrored about the
//!   through line.
//! - **Which models are pieces.** The `Rail_TrackE_*` set is the complete set of standard-gauge straights, curves
//!   and turnouts, so the plain `Rail_Track_*` set is used for nothing but its `Up`/`Down` grades (which the `E`
//!   set lacks). The `_lc` and `_nolc` twins (a land-contact line, a game question) are left out, so that a length
//!   is in the catalog once. Passing loops, `SP`, the skew `LB`/`LE` pieces, poles, buildings and the switch lever
//!   are not pieces.
//!
//! Coordinates are model coordinates: x across, z along the track. A piece's ports run from its lower-z end to its
//! higher-z end (a turnout: the through route from `map2` to `map1`, then the branch end). A heading is in radians
//! clockwise from +z, like everywhere in Náves; [`Pose::y`] is the z of the model.

use naves_formats::odol::OdolModel;
use serde::{Deserialize, Serialize};

use super::{Family, stem};
use crate::roadfit::Pose;

/// What a rail model is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RailPart {
    /// A straight piece.
    Straight,
    /// A curve; [`RailPiece::angle_deg`] is its turn.
    Arc,
    /// A constant-grade ramp that rises towards +z (`Rail_Track_Up_*`).
    Up,
    /// A constant-grade ramp that falls towards +z (`Rail_Track_Down_*`).
    Down,
    /// A turnout whose branch leaves to -x.
    TurnoutL,
    /// A turnout whose branch leaves to +x.
    TurnoutR,
    /// A drivable block laid over a straight at a level crossing (not a track piece).
    CrossingBlock,
    /// A crossing barrier.
    Barrier,
    /// A signal.
    Signal,
    /// A buffer stop. Reserved: no model is classified as one yet (the line breaks are [`RailPart::LineBreak`]).
    BufferStop,
    /// The start (ramp end) of a platform.
    PlatformStart,
    /// A platform segment.
    PlatformSegment,
    /// A bridge for a track.
    Bridge,
    /// A bridge with a ramp end.
    BridgeEnd,
    /// The end of a line.
    LineBreak,
}

/// One rail model of the catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailPiece {
    /// Model path, lower case with backslashes.
    pub model: String,
    /// What it is.
    pub part: RailPart,
    /// The length along the track in metres: the distance between the end points for a straight, the arc length
    /// for a curve, the through route for a turnout; the bounding box or the name's length where there are no
    /// end points.
    pub length_m: f64,
    /// The turn from the first port to the last, positive to the right (+x), 0 for anything but a curve.
    pub angle_deg: f64,
    /// The constant grade of an `Up` (positive) or `Down` (negative) ramp, 0 for any other piece.
    pub grade: f64,
    /// Where the track enters and leaves (see the module doc for the order); a turnout has the branch end as
    /// its third.
    pub ports: Vec<Pose>,
    /// Where the bounding centre, which the ports are measured from, lies from the author's zero: x and z in metres.
    pub centre: (f64, f64),
}

/// The rise of the `Up` and `Down` ramps over their length, in metres (the doc, section 3).
const RAMP_RISE_M: f64 = 0.553;

/// The turn of each curve in degrees, positive to the right: the name's two numbers are not "length, angle"
/// (`L30_20` is 10 degrees over 20 m), so they are listed.
const TURNS: [(&str, f64); 9] = [
    ("tracke_l25_10", -10.0),
    ("tracke_r25_10", 10.0),
    ("tracke_l25_5", -5.0),
    ("tracke_r25_5", 5.0),
    ("tracke_l30_20", -10.0),
    ("tracke_r30_20", 10.0),
    ("tracksmall_7deg", 7.0),
    ("tracksmall_15deg", 15.0),
    ("tracksmall_30deg", 30.0),
];

/// The name without a folder, an extension and the `rail_` prefix, in lower case.
fn short(model: &str) -> String {
    let s = stem(model).to_ascii_lowercase();
    s.strip_prefix("rail_").unwrap_or(&s).to_string()
}

/// What the rail model `model` (a file name, with or without folder and extension) is, `None` for anything the
/// catalog does not use as a piece (see the module doc).
#[must_use]
pub fn classify(model: &str) -> Option<RailPart> {
    let stem_lower = stem(model).to_ascii_lowercase();
    stem_lower.strip_prefix("rail_")?;
    let s = short(model);
    if s.ends_with("_lc") || s.ends_with("_nolc") {
        return None;
    }
    Some(match s.as_str() {
        "tracke_2" | "tracke_4" | "tracke_8" | "tracke_25" | "tracke_40" | "tracksmall_3m"
        | "tracksmall_10m" | "tracksmall_20m" => RailPart::Straight,
        "tracke_turnoutl" | "tracksmall_turnoutl" => RailPart::TurnoutL,
        "tracke_turnoutr" | "tracksmall_turnoutr" => RailPart::TurnoutR,
        "track_up_25" | "track_up_40" => RailPart::Up,
        "track_down_25" | "track_down_40" => RailPart::Down,
        "crossing_block_10" | "crossing_block_25" | "crossing_block_small" => {
            RailPart::CrossingBlock
        }
        "crossing_barrier" => RailPart::Barrier,
        "signals" => RailPart::Signal,
        "linebreak_concrete" | "linebreak_iron" | "linebreak_small" => RailPart::LineBreak,
        "platform_start" => RailPart::PlatformStart,
        "platform_segment" => RailPart::PlatformSegment,
        "bridge_15" | "bridge_15_curve" | "bridge_40" => RailPart::Bridge,
        "bridge_15_end" => RailPart::BridgeEnd,
        s if TURNS.iter().any(|(name, _)| *name == s) => RailPart::Arc,
        _ => return None,
    })
}

/// The rail family a model belongs to: the narrow-gauge set (`Rail_TrackSmall_*`, `Rail_*_Small`), else the
/// standard-gauge one.
#[must_use]
pub fn family_of(model: &str) -> Family {
    let s = short(model);
    if s.starts_with("tracksmall_") || s.ends_with("_small") {
        Family::RailSmall
    } else {
        Family::Rail
    }
}

/// The x and z of the first point of the memory selection `name`, `None` if it is not there or not a number.
fn xz(m: &OdolModel, name: &str) -> Option<(f64, f64)> {
    let p = m.memory.get(name)?.first()?;
    let (x, z) = (f64::from(p[0]), f64::from(p[2]));
    (x.is_finite() && z.is_finite()).then_some((x, z))
}

/// The length in the name, if it ends in one (`_10`, `_25`, `_3m`).
fn named_length(short: &str) -> Option<f64> {
    let last = short.rsplit('_').next()?;
    let digits = last.strip_suffix('m').unwrap_or(last);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn pose(at: (f64, f64), heading: f64) -> Pose {
    Pose {
        x: at.0,
        y: at.1,
        heading,
    }
}

/// The heading of the line from `a` to `b`, clockwise from +z.
fn heading_of(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0).atan2(b.1 - a.1)
}

fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

/// The catalog piece of the model `path` (a rail model of kind `part`), or why it cannot be used (the text starts
/// with the model path).
pub(super) fn piece(m: &OdolModel, path: &str, part: RailPart) -> Result<RailPiece, String> {
    let s = short(path);
    let fail = |why: &str| format!("{path}: {why}");
    let make = |length_m, angle_deg, grade, ports| RailPiece {
        model: path.to_string(),
        part,
        length_m,
        angle_deg,
        grade,
        ports,
        centre: (f64::from(m.centre[0]), f64::from(m.centre[2])),
    };
    if matches!(part, RailPart::TurnoutL | RailPart::TurnoutR) {
        return turnout(m, &s)
            .map(|(length, ports)| make(length, 0.0, 0.0, ports))
            .ok_or_else(|| fail("its end points map1, map2 and map3 are missing"));
    }
    let ends = match (xz(m, "map1"), xz(m, "map2")) {
        (Some(a), Some(b)) => Some(if (a.1, a.0) <= (b.1, b.0) {
            (a, b)
        } else {
            (b, a)
        }),
        _ => None,
    };
    let Some((first, last)) = ends else {
        if matches!(part, RailPart::Arc | RailPart::Up | RailPart::Down) {
            return Err(fail("its end points map1 and map2 are missing"));
        }
        // no end points: the box and the length of the name
        return from_box(m, &s)
            .map(|(length, ports)| make(length, 0.0, 0.0, ports))
            .ok_or_else(|| {
                fail("it has no end points and no usable bounding box or length in its name")
            });
    };
    let chord = distance(first, last);
    let straight = vec![pose(first, 0.0), pose(last, 0.0)];
    Ok(match part {
        RailPart::Arc => {
            let (length, angle, ports) = arc(&s, first, last);
            make(length, angle, 0.0, ports)
        }
        RailPart::Up | RailPart::Down => {
            let rise = if part == RailPart::Up {
                RAMP_RISE_M
            } else {
                -RAMP_RISE_M
            };
            make(
                chord,
                0.0,
                rise / named_length(&s).unwrap_or(chord),
                straight,
            )
        }
        _ => make(chord, 0.0, 0.0, straight),
    })
}

/// The through length and the ports of a turnout: through route from `map2` to `map1`, then the branch end `map3`.
fn turnout(m: &OdolModel, short: &str) -> Option<(f64, Vec<Pose>)> {
    let (map1, map2, mut map3) = (xz(m, "map1")?, xz(m, "map2")?, xz(m, "map3")?);
    if short == "tracke_turnoutr" {
        // the stored map3 of this model leaves to the wrong side: the branch is the mirror of the left one's
        map3.0 = 2.0 * map2.0 - map3.0;
    }
    let through = heading_of(map2, map1);
    Some((
        distance(map1, map2),
        vec![
            pose(map2, through),
            pose(map1, through),
            pose(map3, heading_of(map2, map3)),
        ],
    ))
}

/// The length and the ports of a model without end points: from its bounding box and the length in its name.
fn from_box(m: &OdolModel, short: &str) -> Option<(f64, Vec<Pose>)> {
    let (lo, hi) = (m.bbox_min, m.bbox_max);
    let finite = lo.iter().chain(&hi).all(|v| v.is_finite());
    let length = named_length(short).unwrap_or(f64::from(hi[2]) - f64::from(lo[2]));
    if !finite || length <= 0.0 || !length.is_finite() {
        return None;
    }
    let x = f64::midpoint(f64::from(lo[0]), f64::from(hi[0]));
    let z = f64::midpoint(f64::from(lo[2]), f64::from(hi[2]));
    Some((
        length,
        vec![
            pose((x, z - length / 2.0), 0.0),
            pose((x, z + length / 2.0), 0.0),
        ],
    ))
}

/// The arc length, the turn in degrees and the ports of the curve `short` between `first` and `last`.
fn arc(short: &str, first: (f64, f64), last: (f64, f64)) -> (f64, f64, Vec<Pose>) {
    let angle = TURNS
        .iter()
        .find(|(name, _)| *name == short)
        .map_or(0.0, |(_, a)| *a);
    let theta = angle.to_radians();
    let half = theta.abs() / 2.0;
    let chord = distance(first, last);
    // the arc is longer than its chord by half the turn over its sine
    let length = if half > 1e-9 {
        chord * half / half.sin()
    } else {
        chord
    };
    // the large curves are symmetric about the chord; the small ones start along the axis
    let (start, end) = if short.starts_with("tracksmall_") {
        (0.0, theta)
    } else {
        (-theta / 2.0, theta / 2.0)
    };
    (length, angle, vec![pose(first, start), pose(last, end)])
}
