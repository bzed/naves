// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of the forest objects (design 5.7): by id only, never by model or place. An edit moves, turns,
//! replaces or deletes its object; no other object is moved, and none takes the place of a deleted one.
//!
//! - An object the build placed, moved: it stands at the place and heading of the edit, whatever the rules say.
//! - A random candidate the build did not choose, or a mapped object it left out, moved or replaced: it is built
//!   all the same, from the place and heading the edit was made for.
//! - A mapped object that OpenStreetMap no longer has (or an id of neither kind), moved or replaced: it is kept as
//!   an object of its own without an id, and reported as orphaned. A deletion of it is dropped.

use std::collections::BTreeMap;

use super::models::{forest_model, seat_of};
use super::random::is_random_feature;
use super::space::kept_free;
use super::{FOREST_PRESET, ForestObject, ForestryBuilt};
use crate::heightmap::Heightmap;
use crate::objects::{Leaning, ObjectId, OrphanedEdit, Override, PinnedEdit, PlacedObject, Tilt};
use crate::surround::{KeepKind, KeptShape, Outline};

/// What a model that is not of the table keeps free around its point, in metres.
const FOREIGN_FREE_M: f64 = 3.0;

/// The forest objects after the edits, in the order of their ids (an orphan is sorted by the id of its edit).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditedForest {
    /// The objects.
    pub objects: Leaning,
    /// What they keep free of plants.
    pub kept: Vec<KeptShape>,
    /// The edits, other than deletions, of mapped objects that are gone, and those that cannot be built (a place
    /// off the map, a number that is not finite), in the order of their ids.
    pub orphans: Vec<OrphanedEdit>,
    /// The ids of the edits that took an object, in the order of the ids.
    pub applied: Vec<ObjectId>,
}

/// One object of the result.
struct Item {
    object: PlacedObject,
    zero_m: f64,
    tilt: Tilt,
    kept: Vec<KeptShape>,
}

/// A model at a place.
#[derive(Clone)]
struct Stance {
    model: String,
    at: (f64, f64),
    yaw: f64,
}

fn placed(id: Option<ObjectId>, stance: Stance) -> PlacedObject {
    PlacedObject {
        id,
        model: stance.model,
        x: stance.at.0,
        y: stance.at.1,
        yaw: stance.yaw,
        scale: 1.0,
    }
}

/// An object as the build made it.
fn unedited(object: &ForestObject) -> Item {
    let stance = Stance {
        model: object.model.path.to_owned(),
        at: object.at,
        yaw: object.yaw,
    };
    Item {
        object: placed(Some(object.id.clone()), stance),
        zero_m: object.seat.zero_m,
        tilt: object.seat.tilt,
        kept: kept_free(object),
    }
}

/// An object where an edit has it: seated anew, by the rule of its kind for a model of the table, else upright with
/// its zero on the ground.
fn seated(id: &ObjectId, keeps_id: bool, stance: Stance, heightmap: &Heightmap) -> Item {
    let (at, yaw) = (stance.at, stance.yaw);
    let own = keeps_id.then(|| id.clone());
    if let Some(model) = forest_model(&stance.model) {
        let object = ForestObject {
            id: id.clone(),
            model,
            at,
            yaw,
            seat: seat_of(model, at, yaw, heightmap),
        };
        Item {
            zero_m: object.seat.zero_m,
            tilt: object.seat.tilt,
            kept: kept_free(&object),
            object: placed(own, stance),
        }
    } else {
        let free = KeptShape {
            kind: KeepKind::ForestObject,
            outline: Outline::Strip {
                line: vec![at],
                half_m: 0.0,
            },
            trees_m: FOREIGN_FREE_M,
            bushes_m: FOREIGN_FREE_M,
            crown_air_m: None,
            way: None,
        };
        Item {
            zero_m: heightmap.sample_game(at.0, at.1),
            tilt: Tilt::default(),
            kept: vec![free],
            object: placed(own, stance),
        }
    }
}

/// The model and place the edit asks for, from the object as it is (`base`); `None` for a deletion.
fn edited_stance(edit: &Override, base: Stance) -> Option<Stance> {
    match edit {
        Override::Deleted => None,
        &Override::Moved { x, y, yaw } => Some(Stance {
            at: (x, y),
            yaw,
            ..base
        }),
        Override::Replaced { model } => Some(Stance {
            model: model.clone(),
            ..base
        }),
    }
}

/// Where to report an edit that places nothing or an object of its own.
pub(crate) fn orphan_at(edit: &PinnedEdit) -> (f64, f64) {
    let finite = |at: (f64, f64)| at.0.is_finite() && at.1.is_finite();
    match edit.edit {
        Override::Moved { x, y, .. } if finite((x, y)) => (x, y),
        _ if finite(edit.generated_at) => edit.generated_at,
        _ => (0.0, 0.0),
    }
}

/// A mapped object that was left out and now has an edit is no finding any more.
fn drop_left_out(built: &mut ForestryBuilt, feature: &str) {
    let report = &mut built.report;
    built.left_out.retain(|left| {
        let found = left.feature() == feature;
        if found {
            // a feeding place counts as a rack
            let count = if left.kind == super::models::ObjectKind::Stand {
                &mut report.hunting_stand
            } else {
                &mut report.feed_rack
            };
            count.left_out = count.left_out.saturating_sub(1);
        }
        !found
    });
}

/// Applies the edits of the preset `forest` to the forest objects; of two edits of one id the later one wins.
/// Heights are taken from `heightmap`, the finished terrain. An object that an edit puts off the map, or at a number
/// that is not finite, is not built. A left-out mapped object that has an edit is taken from `built.left_out` and
/// from the report, unless its edit cannot be built.
pub fn apply_forest_edits(
    built: &mut ForestryBuilt,
    edits: &[PinnedEdit],
    heightmap: &Heightmap,
) -> EditedForest {
    let by_id: BTreeMap<&ObjectId, &PinnedEdit> = edits
        .iter()
        .filter(|e| e.id.preset == FOREST_PRESET)
        .map(|e| (&e.id, e))
        .collect();
    let extent_m = f64::from(heightmap.cell_m) * f64::from(heightmap.size);
    let on_map = |v: f64| (0.0..=extent_m).contains(&v);
    let mut items: BTreeMap<ObjectId, Item> = built
        .objects
        .iter()
        .map(|o| (o.id.clone(), unedited(o)))
        .collect();
    let mut edited = EditedForest::default();
    for (&id, &edit) in &by_id {
        let found = items.remove(id);
        let left_out = found.is_none()
            && built
                .left_out
                .iter()
                .any(|left| id.slot == 0 && left.feature() == id.feature);
        // whether the object still has its source: placed, left out or a random candidate
        let known = found.is_some() || left_out || is_random_feature(&id.feature);
        let base = match found {
            Some(item) => Stance {
                model: item.object.model,
                at: (item.object.x, item.object.y),
                yaw: item.object.yaw,
            },
            None => Stance {
                model: edit.generated_model.clone(),
                at: edit.generated_at,
                yaw: edit.generated_yaw,
            },
        };
        let Some(stance) = edited_stance(&edit.edit, base) else {
            if known {
                edited.applied.push(id.clone());
                drop_left_out(built, &id.feature);
            }
            continue;
        };
        let buildable = on_map(stance.at.0) && on_map(stance.at.1) && stance.yaw.is_finite();
        if !(known && buildable) {
            edited.orphans.push(OrphanedEdit {
                id: id.clone(),
                at: orphan_at(edit),
            });
        }
        if !buildable {
            continue;
        }
        if known {
            edited.applied.push(id.clone());
            drop_left_out(built, &id.feature);
        }
        items.insert(id.clone(), seated(id, known, stance, heightmap));
    }
    for item in items.into_values() {
        edited.objects.objects.push(item.object);
        edited.objects.zeros_m.push(narrow(item.zero_m));
        edited.objects.tilts.push(item.tilt);
        edited.kept.extend(item.kept);
    }
    edited
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a terrain height is far within f32"
)]
fn narrow(v: f64) -> f32 {
    v as f32
}
