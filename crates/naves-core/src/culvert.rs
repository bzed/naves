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

use crate::bridgekind::{BridgeFit, BridgeKind, CulvertCrossing};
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
    /// The height of the model's origin: the crossing's `bottom` less the pipe's bottom above its origin, scaled.
    pub height: f64,
}

/// The rotation, clockwise from north, that lays the axis of `pipe` along `heading` (east, north).
fn yaw_for(pipe: &Pipe, heading: (f64, f64)) -> f64 {
    let along = heading.0.atan2(heading.1);
    // the model's z axis points at the yaw, its x axis a quarter turn clockwise of it
    if pipe.axis_x {
        along - std::f64::consts::FRAC_PI_2
    } else {
        along
    }
}

/// The pipes of the culvert at `crossing`: `count` end to end along the stream, centred on the crossing, each
/// at the crossing's scale, with its bottom at the crossing's `bottom`.
fn crossing_pipes(
    stretch: &str,
    crossing: &CulvertCrossing,
    pipe: &Pipe,
    first_slot: u32,
) -> Vec<PlacedPipe> {
    let yaw = yaw_for(pipe, crossing.heading);
    let height = crossing.bottom - pipe.bottom * crossing.scale;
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
            }
        })
        .collect()
}

/// The pipe objects of every culvert among `fits`, in the order of the fits and, within a bridge, of its crossings.
#[must_use]
pub fn pipe_objects(fits: &[BridgeFit]) -> Vec<PlacedPipe> {
    let mut out = Vec::new();
    for fit in fits {
        let BridgeKind::Culvert { crossings, pipe } = &fit.kind else {
            continue;
        };
        let mut slot = 0_u32;
        for crossing in crossings {
            let pipes = crossing_pipes(&fit.stretch, crossing, pipe, slot);
            slot = slot.saturating_add(u32::try_from(pipes.len()).unwrap_or(u32::MAX));
            out.extend(pipes);
        }
    }
    out
}
