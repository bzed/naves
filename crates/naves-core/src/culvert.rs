// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pipes of a culvert ([`crate::bridgekind::BridgeKind::Culvert`]) as world objects.
//!
//! A road over a small stream is plain road on an embankment; the stream runs through concrete pipes laid end to
//! end along it. The terrain is not cut for them: a pipe is scaled down to the room under the road (never below the
//! stream's width) and may be stuck into the ground at both ends, it need not be passable or visible.
//!
//! The pipe's model origin is taken to lie on the pipe's axis, in the middle of its length (the catalog knows only
//! how far its lowest point is below the origin, see [`crate::catalog::Pipe::bottom`]).

use crate::bridgekind::{BridgeFit, BridgeKind, COVER_M, CulvertCrossing, PIPE_SHOW_M};
use crate::catalog::Pipe;
use crate::objects::{ObjectId, PlacedObject};

/// The preset of the object ids of the pipes (`culvert/<bridge stretch>/<number>`).
pub const PIPE_PRESET: &str = "culvert";

/// A pipe object and the height of its model origin.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedPipe {
    /// The object: the pipe model at its place, turned so that its axis lies along the stream, at the crossing's
    /// scale.
    pub object: PlacedObject,
    /// The height of the model's origin: the pipe's bottom (the crossing's `bottom`, or lower where the road as built
    /// stands lower, so that the pipe's top stays [`COVER_M`] under it) less the pipe's bottom above its origin,
    /// scaled.
    pub height: f64,
    /// How far its heading points up, in radians: a pipe on a bed that falls along its heading leans down.
    pub pitch: f64,
    /// How far its right side points down, in radians: the axis of a model that lies along its x axis points there.
    pub roll: f64,
}

/// The rotation, clockwise from north, that lays the axis of `pipe` along `heading` (east, north).
pub(crate) fn yaw_for(pipe: &Pipe, heading: (f64, f64)) -> f64 {
    let along = heading.0.atan2(heading.1);
    // the model's z axis points at the yaw, its x axis a quarter turn clockwise of it
    if pipe.axis_x {
        along - std::f64::consts::FRAC_PI_2
    } else {
        along
    }
}

/// The pipes of the culvert at `crossing`: none where the road as built lowers them under the ground (see
/// [`PIPE_SHOW_M`]), else `count` end to end along the stream, centred on the crossing, each
/// at the crossing's scale, with its bottom at the crossing's `bottom`.
fn crossing_pipes(
    stretch: &str,
    crossing: &CulvertCrossing,
    pipe: &Pipe,
    first_slot: u32,
    road: f64,
) -> Vec<PlacedPipe> {
    let yaw = yaw_for(pipe, crossing.heading);
    // the road as built may stand lower than the bridge line the crossing was measured against (the height solve cut
    // it into the ground): the pipe's top stays COVER_M under the road as built
    let under_road = road - COVER_M - pipe.diameter * crossing.scale;
    let bottom = if under_road.is_finite() {
        crossing.bottom.min(under_road)
    } else {
        crossing.bottom
    };
    // lowered so far that the pipe's top no longer shows above the stream's ground: no pipe
    if bottom + pipe.diameter * crossing.scale < crossing.ground + PIPE_SHOW_M {
        return Vec::new();
    }
    let height = bottom - pipe.bottom * crossing.scale;
    let n = crossing.count.max(1);
    (0..n)
        .zip(first_slot..)
        .map(|(i, slot)| {
            let from_middle = (f64::from(u32::try_from(i).unwrap_or(u32::MAX))
                - (f64::from(u32::try_from(n).unwrap_or(u32::MAX)) - 1.0) / 2.0)
                * pipe.length
                * crossing.scale;
            PlacedPipe {
                object: PlacedObject {
                    id: Some(ObjectId {
                        feature: stretch.to_string(),
                        preset: PIPE_PRESET.to_string(),
                        slot,
                    }),
                    model: pipe.model.clone(),
                    x: crossing.at.0 + from_middle * crossing.heading.0,
                    y: crossing.at.1 + from_middle * crossing.heading.1,
                    yaw,
                    scale: crossing.scale,
                },
                height,
                pitch: 0.0,
                roll: 0.0,
            }
        })
        .collect()
}

/// The pipe objects of every culvert among `fits`, in the order of the fits and, within a bridge, of its crossings.
#[must_use]
pub fn pipe_objects(fits: &[BridgeFit], road: &dyn Fn((f64, f64)) -> f64) -> Vec<PlacedPipe> {
    let mut out = Vec::new();
    for fit in fits {
        let BridgeKind::Culvert { crossings, pipe } = &fit.kind else {
            continue;
        };
        let mut slot = 0_u32;
        for crossing in crossings {
            let pipes = crossing_pipes(&fit.stretch, crossing, pipe, slot, road(crossing.at));
            slot = slot.saturating_add(u32::try_from(pipes.len()).unwrap_or(u32::MAX));
            out.extend(pipes);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::WaterKind;

    fn pipe() -> Pipe {
        Pipe {
            model: "pipe.p3d".to_string(),
            length: 3.0,
            diameter: 2.5,
            axis_x: false,
            bottom: -1.25,
        }
    }

    fn crossing() -> CulvertCrossing {
        // a stream at 100 m under a 3.5 m fill: a 2 m pipe (scale 0.8) resting on the ground
        CulvertCrossing {
            kind: WaterKind::Stream,
            at: (10.0, 20.0),
            heading: (0.0, 1.0),
            ground: 100.0,
            height: 3.5,
            scale: 0.8,
            bottom: 100.0,
            count: 2,
        }
    }

    #[test]
    fn a_pipe_under_a_road_cut_below_its_line_goes_down_with_the_road() {
        // the road was built 2.5 m below the line: the pipe's top stays 0.5 m under the road as built, and still
        // shows 0.5 m above the ground
        let pipes = crossing_pipes("s", &crossing(), &pipe(), 0, 101.0);
        assert_eq!(pipes.len(), 2);
        for p in &pipes {
            let top = p.height + 1.25 * 0.8;
            assert!((top - (101.0 - COVER_M)).abs() < 1e-9, "{}", p.height);
        }
    }

    #[test]
    fn a_road_above_the_line_leaves_the_pipe_where_the_crossing_put_it() {
        let pipes = crossing_pipes("s", &crossing(), &pipe(), 0, 110.0);
        assert!((pipes[0].height - (100.0 + 1.25 * 0.8)).abs() < 1e-9);
        let unknown = crossing_pipes("s", &crossing(), &pipe(), 0, f64::NAN);
        assert!((unknown[0].height - (100.0 + 1.25 * 0.8)).abs() < 1e-9);
    }

    #[test]
    fn a_road_cut_so_low_that_the_pipe_would_lie_buried_gets_no_pipe() {
        // the road as built at 100.5 m: the pipe's top would lie at 100.0 m, not 0.3 m above the ground
        assert_eq!(crossing_pipes("s", &crossing(), &pipe(), 0, 100.5).len(), 0);
        // at 100.9 m its top lies 0.4 m above the ground: it shows
        assert_eq!(crossing_pipes("s", &crossing(), &pipe(), 0, 100.9).len(), 2);
    }
}
