// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of crosses (issue #140): followed by place like the edits of the rocks
//! ([`crate::rocks::apply_rock_edits`]). A moved or replaced cross is seated anew where it is.

use super::{CROSS_PRESET, LEAST_M, SINK_SHARE, SUMMIT_CROSS, cross_model};
use crate::heightmap::Heightmap;
use crate::objects::{Leaning, ObjectId, OrphanedEdit, Override, PinnedEdit, PlacedObject, Tilt};
use crate::rocks::rock_model;
use crate::seat::{Seat, seat_upright};
use crate::vegetation::edits::{TreeOrigin, edit_trees};

/// The crosses after the user's edits.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditedCrosses {
    /// The crosses and the stones at their feet: the generated ones in their order, then those of edits that found
    /// none.
    pub objects: Leaning,
    /// The edits that found no cross, or put one where it cannot be built.
    pub orphans: Vec<OrphanedEdit>,
    /// The ids of the edits that took a cross, in the order of the ids.
    pub applied: Vec<ObjectId>,
}

/// Whether `id` names a cross or a stone at its foot (a cross id is `cross/node:1234/0`).
#[must_use]
pub fn is_cross(id: &ObjectId) -> bool {
    id.preset == CROSS_PRESET
}

/// The seat of an object that the user moved or replaced: a cross of our table has its foot [`SINK_SHARE`] of its
/// scale into the ground, a stone of the rock stage lies on it, and anything else stands with its zero on it.
fn reseat(object: &PlacedObject, hm: &Heightmap) -> Seat {
    let at = (object.x, object.y);
    let sink = SINK_SHARE * object.scale;
    match cross_model(&object.model) {
        Some(_cross) => Seat {
            zero_m: hm.sample_game(at.0, at.1) - sink,
            buried_m: 0.0,
            tilt: Tilt::default(),
        },
        None => Seat {
            tilt: Tilt::default(),
            ..match rock_model(&object.model) {
                Some(model) => seat_upright(&model.shape, at, object.yaw, hm),
                None => Seat {
                    zero_m: hm.sample_game(at.0, at.1),
                    buried_m: 0.0,
                    tilt: Tilt::default(),
                },
            }
        },
    }
}

/// The edit among `edits` that put `object` where it is: a move to there, or another model for what was there. Of two
/// edits of one id the later one counts.
fn edit_of<'a>(
    object: &PlacedObject,
    edits: &'a [PinnedEdit],
    ids: &[ObjectId],
) -> Option<&'a PinnedEdit> {
    let same = |a: f64, b: f64| a.to_bits() == b.to_bits();
    ids.iter().find_map(|id| {
        let edit = edits.iter().rev().find(|edit| &edit.id == id)?;
        let put = match &edit.edit {
            &Override::Moved { x, y, yaw } => {
                same(x, object.x) && same(y, object.y) && same(yaw, object.yaw)
            }
            Override::Replaced { model } => {
                let (x, y) = edit.generated_at;
                model == &object.model && same(x, object.x) && same(y, object.y)
            }
            Override::Deleted => false,
        };
        put.then_some(edit)
    })
}

/// Applies the `edits` of the preset [`CROSS_PRESET`] to the crosses `objects` (each with the seat the stage gave it), on the finished terrain `hm`. A
/// cross that an edit puts off the map, or at a number that is not finite, is not built, and the edit is reported
/// under its own id.
#[must_use]
pub fn apply_cross_edits(
    objects: &[(PlacedObject, Seat)],
    edits: &[PinnedEdit],
    hm: &Heightmap,
) -> EditedCrosses {
    let edits: Vec<PinnedEdit> = (edits.iter().filter(|edit| is_cross(&edit.id)))
        .cloned()
        .collect();
    let edits = edits.as_slice();
    let generated: Vec<PlacedObject> = objects.iter().map(|(object, _)| object.clone()).collect();
    let edited = edit_trees(&generated, edits);
    let extent_m = f64::from(hm.cell_m) * f64::from(hm.size);
    let on_map = |v: f64| (0.0..=extent_m).contains(&v);
    // the edits that became an object of their own, in the order of those objects: a deletion becomes none
    let mut unmatched = (edited.orphans.iter())
        .filter_map(|orphan| edits.iter().rev().find(|edit| edit.id == orphan.id))
        .filter(|edit| edit.edit != Override::Deleted)
        .map(|edit| edit.id.clone())
        .collect::<Vec<ObjectId>>()
        .into_iter();
    let mut out = EditedCrosses {
        orphans: edited.orphans,
        applied: edited.applied,
        ..EditedCrosses::default()
    };
    let placed = edited.objects.into_iter().zip(&edited.origins).enumerate();
    for (index, (mut object, origin)) in placed {
        let replaced_by = edited.replaced_by.get(&index);
        if let Some(edit) = replaced_by.and_then(|id| edits.iter().rev().find(|e| &e.id == id)) {
            (object.x, object.y) = edit.generated_at;
            object.yaw = edit.generated_yaw;
        }
        let orphan = matches!(origin, TreeOrigin::Orphan);
        if orphan {
            // it keeps the id of its edit; the size of a summit's cross is not in the edit, so it is the least one
            object.id = unmatched.next();
            if cross_model(&object.model).is_some_and(|m| m.path == SUMMIT_CROSS.path) {
                object.scale = LEAST_M / SUMMIT_CROSS.height();
            }
        }
        if !(on_map(object.x) && on_map(object.y) && object.yaw.is_finite()) {
            // an orphan is already listed
            if let Some(edit) = edit_of(&object, edits, &out.applied).filter(|_| !orphan) {
                out.applied.retain(|id| id != &edit.id);
                out.orphans.push(OrphanedEdit {
                    id: edit.id.clone(),
                    at: crate::forestry::edits::orphan_at(edit),
                });
            }
            continue;
        }
        let seat = match *origin {
            TreeOrigin::Generated(i) => objects.get(i).map(|(_, seat)| *seat),
            TreeOrigin::Moved(_) | TreeOrigin::Replaced(_) | TreeOrigin::Orphan => None,
        }
        .unwrap_or_else(|| reseat(&object, hm));
        out.objects.objects.push(object);
        out.objects.zeros_m.push(narrow(seat.zero_m));
        out.objects.tilts.push(seat.tilt);
    }
    for orphan in &mut out.orphans {
        if !(orphan.at.0.is_finite() && orphan.at.1.is_finite())
            && let Some(edit) = edits.iter().rev().find(|edit| edit.id == orphan.id)
        {
            orphan.at = crate::forestry::edits::orphan_at(edit);
        }
    }
    out.orphans.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a terrain height is far within f32"
)]
fn narrow(v: f64) -> f32 {
    v as f32
}
