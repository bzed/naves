// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The pipes of a culvert ([`crate::bridgekind::BridgeKind::Culvert`]) as world objects, and the ground at their
//! mouths.
//!
//! A road over a small stream is plain road on an embankment; the stream runs through concrete pipes laid end to
//! end along it. A game check once showed such pipes invisible: the terrain kept a bench beside the road and
//! covered both ends. [`open_mouths`] therefore cuts a channel at each end of every pipe row down to the pipe's
//! bottom and grades it back up to the ground; it runs after the earthworks of the roads, so nothing fills it
//! again.
//!
//! The pipe's model origin is taken to lie on the pipe's axis, in the middle of its length (the catalog knows only
//! how far its lowest point is below the origin, see [`crate::catalog::Pipe::bottom`]).

use crate::bridgekind::{BridgeFit, BridgeKind, CulvertCrossing};
use crate::catalog::Pipe;
use crate::conform::{CUT_SLOPE, MAX_EARTHWORK_M};
use crate::heightmap::Heightmap;
use crate::objects::{ObjectId, PlacedObject};

/// How far the channel at each end of a pipe row keeps the pipe's bottom height, from the pipe end outwards, in
/// metres. Beyond it the ground is graded back up to the original ground at [`CUT_SLOPE`].
pub const MOUTH_M: f64 = 3.0;
/// How far the channel reaches to each side past the pipe's diameter, in metres: the channel is the diameter plus
/// this much on both sides wide, as a whole.
pub const MOUTH_SIDE_M: f64 = 0.5;
/// How far above the bridge line the fill beside the pipes may stand, in metres: the road is held to the line, the
/// rounding of the ground around it may lie a little over it.
pub const ROW_CAP_SLACK_M: f64 = 0.3;

/// The preset of the object ids of the pipes (`culvert/<bridge stretch>/<number>`).
pub const PIPE_PRESET: &str = "culvert";

/// A pipe object and the height of its model origin.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedPipe {
    /// The object: the pipe model at its place, turned so that its axis lies along the stream, unscaled.
    pub object: PlacedObject,
    /// The height of the model's origin: the ground at the crossing less the pipe's bottom above its origin.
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
/// with its bottom at the crossing's ground.
fn crossing_pipes(
    stretch: &str,
    crossing: &CulvertCrossing,
    pipe: &Pipe,
    first_slot: u32,
) -> Vec<PlacedPipe> {
    let yaw = yaw_for(pipe, crossing.heading);
    let height = crossing.ground - pipe.bottom;
    let n = crossing.count.max(1);
    (0..n)
        .zip(first_slot..)
        .map(|(i, slot)| {
            let from_middle = (f64::from(u32::try_from(i).unwrap_or(u32::MAX))
                - (f64::from(u32::try_from(n).unwrap_or(u32::MAX)) - 1.0) / 2.0)
                * pipe.length;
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
                    scale: 1.0,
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

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "heights are far inside the f32 range"
    )]
    let v = v as f32;
    v
}

/// Opens the mouths of the culverts among `fits` in `heightmap`, which must be the terrain after the earthworks of
/// the roads: at each end of a pipe row the ground is cut down to the pipe's bottom over a channel as wide as the
/// pipe's diameter plus [`MOUTH_SIDE_M`] on each side, for [`MOUTH_M`] from the pipe end along the stream, and graded
/// up from there to the ground at [`CUT_SLOPE`], in every direction, for at most [`MAX_EARTHWORK_M`]. The ground is
/// only ever lowered here. Over the pipe row itself the ground is held down to the bridge line (plus
/// [`ROW_CAP_SLACK_M`]), so that the fill around the pipes does not stand over the road.
pub fn open_mouths(heightmap: &mut Heightmap, fits: &[BridgeFit]) {
    for fit in fits {
        if let BridgeKind::Culvert { crossings, pipe } = &fit.kind {
            for crossing in crossings {
                open_crossing(heightmap, crossing, pipe);
            }
        }
    }
}

/// `v`, a whole number from 0 to the grid's last index, as an index.
fn index_of(v: f64) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the grid and whole"
    )]
    let i = v as u32;
    i
}

fn open_crossing(heightmap: &mut Heightmap, crossing: &CulvertCrossing, pipe: &Pipe) {
    let cell = f64::from(heightmap.cell_m);
    if !(cell.is_finite() && cell > 0.0) {
        return;
    }
    let (hx, hy) = crossing.heading;
    let half_row =
        f64::from(u32::try_from(crossing.count.max(1)).unwrap_or(u32::MAX)) * pipe.length / 2.0;
    let half_width = pipe.diameter / 2.0 + MOUTH_SIDE_M;
    let bottom = crossing.ground;
    let cap = crossing.ground + crossing.height + ROW_CAP_SLACK_M;
    let reach = half_row + MOUTH_M + MAX_EARTHWORK_M + half_width;
    let last = f64::from(heightmap.size.saturating_sub(1));
    let range = |centre: f64| {
        let low = ((centre - reach) / cell).floor().clamp(0.0, last);
        let high = ((centre + reach) / cell).ceil().clamp(0.0, last);
        (low, high)
    };
    let ((c0, c1), (r0, r1)) = (range(crossing.at.0), range(crossing.at.1));
    for row in index_of(r0)..=index_of(r1) {
        for col in index_of(c0)..=index_of(c1) {
            let (dx, dy) = (
                f64::from(col) * cell - crossing.at.0,
                f64::from(row) * cell - crossing.at.1,
            );
            let along = dx * hx + dy * hy;
            let across = -dx * hy + dy * hx;
            let past_end = along.abs() - half_row;
            let target = if past_end < 0.0 {
                // over the pipes: the fill may not stand over the road
                if across.abs() > half_width {
                    continue;
                }
                cap
            } else {
                let beyond = (past_end - MOUTH_M).max(0.0);
                let aside = (across.abs() - half_width).max(0.0);
                bottom + CUT_SLOPE * beyond.hypot(aside)
            };
            let index =
                usize::try_from(u64::from(row) * u64::from(heightmap.size) + u64::from(col));
            if let Some(h) = index.ok().and_then(|i| heightmap.h.get_mut(i))
                && f64::from(*h) > target
            {
                *h = narrow(target);
            }
        }
    }
}
