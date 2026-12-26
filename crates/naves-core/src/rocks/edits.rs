// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of rocks (design 5.8): followed by place like the edits of trees
//! ([`crate::vegetation::edits`]). A moved or replaced rock is seated anew where it is. A replaced one stands where
//! the edit was made, also when the rebuild put its rock a little elsewhere: the trees gave way there
//! ([`under_replaced_stones`]).

use std::collections::BTreeMap;

use super::place::{LEAN_DEG, leaned_outline};
use super::{BIG_ROCK_MODELS, Rock, rock_model};
use crate::fill::Form;
use crate::forestry::edits::orphan_at;
use crate::heightmap::Heightmap;
use crate::objects::{Leaning, ObjectId, OrphanedEdit, Override, PinnedEdit, PlacedObject, Tilt};
use crate::seat::{Seat, seat_lying};
use crate::surround::{KeepKind, KeptShape, Outline, keep_free_m};
use crate::vegetation::edits::{TreeOrigin, edit_trees};

/// What a model that is not a rock keeps free around its point where it takes the place of a big rock, in metres.
const FOREIGN_FREE_M: f64 = 3.0;

/// The rocks after the edits.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EditedRocks {
    /// The rocks: the generated ones in their order, then those of edits that found none.
    pub objects: Leaning,
    /// Whether each of `objects` is a big rock.
    pub big: Vec<bool>,
    /// The edits that found no rock, or put one where it cannot be built.
    pub orphans: Vec<OrphanedEdit>,
    /// The ids of the edits that took a rock, in the order of the ids.
    pub applied: Vec<ObjectId>,
}

/// Whether `id` names a big rock (a rock id is `rock/<kind>:<tile x>:<tile y>/<number>`).
#[must_use]
pub fn is_big_rock(id: &ObjectId) -> bool {
    id.feature.starts_with("big:")
}

fn object_of(rock: &Rock) -> PlacedObject {
    PlacedObject {
        id: Some(rock.id.clone()),
        model: rock.model.path.to_owned(),
        x: rock.at.0,
        y: rock.at.1,
        yaw: rock.yaw,
        scale: rock.scale,
    }
}

/// The seat of a rock that the user moved or replaced: a rock model lies on the ground as a generated one does
/// (without the random extra depth), any other stands upright with its zero on the ground.
fn reseat(object: &PlacedObject, hm: &Heightmap) -> Seat {
    let at = (object.x, object.y);
    match rock_model(&object.model) {
        Some(model) => seat_lying(
            &model.shape,
            at,
            object.yaw,
            object.scale,
            LEAN_DEG.to_radians(),
            model.zero_sink_m * object.scale,
            hm,
        ),
        None => Seat {
            zero_m: hm.sample_game(at.0, at.1),
            buried_m: 0.0,
            tilt: Tilt::default(),
        },
    }
}

/// The edit among those of `ids` that put `object` where it is: a move to there, or another model for the rock that
/// was there. Of two edits of one id the later one counts.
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

/// Whether `model` is one of the big rocks.
fn is_big_model(model: &str) -> bool {
    rock_model(model).is_some_and(|m| BIG_ROCK_MODELS.contains(m))
}

/// Applies `edits` (those of rocks of one kind) to `rocks`, see [`crate::vegetation::edits::edit_trees`]. Heights
/// are taken from `hm`, the finished terrain. A rock that an edit puts off the map, or at a number that is not
/// finite, is not built, and the edit is reported under its own id.
#[must_use]
pub fn apply_rock_edits(rocks: &[Rock], edits: &[PinnedEdit], hm: &Heightmap) -> EditedRocks {
    let generated: Vec<PlacedObject> = rocks.iter().map(object_of).collect();
    let edited = edit_trees(&generated, edits);
    let extent_m = f64::from(hm.cell_m) * f64::from(hm.size);
    let on_map = |v: f64| (0.0..=extent_m).contains(&v);
    let unmatched: Vec<ObjectId> = edited.orphans.iter().map(|o| o.id.clone()).collect();
    let mut out = EditedRocks {
        orphans: edited.orphans,
        applied: edited.applied,
        ..EditedRocks::default()
    };
    let objects = edited.objects.into_iter().zip(&edited.origins).enumerate();
    for (index, (mut object, origin)) in objects {
        let replaced_by = edited.replaced_by.get(&index);
        if let Some(edit) = replaced_by.and_then(|id| edits.iter().rev().find(|e| &e.id == id)) {
            (object.x, object.y) = edit.generated_at;
            object.yaw = edit.generated_yaw;
        }
        let orphan = matches!(origin, TreeOrigin::Orphan);
        if !(on_map(object.x) && on_map(object.y) && object.yaw.is_finite()) {
            // an orphan is already listed
            if let Some(edit) = edit_of(&object, edits, &out.applied).filter(|_| !orphan) {
                out.applied.retain(|id| id != &edit.id);
                out.orphans.push(OrphanedEdit {
                    id: edit.id.clone(),
                    at: orphan_at(edit),
                });
            }
            continue;
        }
        let seat = match *origin {
            TreeOrigin::Generated(i) => rocks.get(i).map(|r| r.seat),
            TreeOrigin::Moved(_) | TreeOrigin::Replaced(_) | TreeOrigin::Orphan => None,
        }
        .unwrap_or_else(|| reseat(&object, hm));
        // the kind is that of the id, for an object of its own that of its edit's; a big model is big in any case
        let id = object.id.as_ref().or_else(|| {
            edit_of(&object, edits, &unmatched)
                .filter(|_| orphan)
                .map(|edit| &edit.id)
        });
        out.big
            .push(is_big_model(&object.model) || id.is_some_and(is_big_rock));
        out.objects.objects.push(object);
        out.objects.zeros_m.push(narrow(seat.zero_m));
        out.objects.tilts.push(seat.tilt);
    }
    for orphan in &mut out.orphans {
        if !(orphan.at.0.is_finite() && orphan.at.1.is_finite())
            && let Some(edit) = edits.iter().rev().find(|edit| edit.id == orphan.id)
        {
            orphan.at = orphan_at(edit);
        }
    }
    out.orphans.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// What the big rocks that `edits` put in the place of stones keep free of plants, from the edits alone: the stones
/// are placed after the trees, so the trees cannot ask for them. Each is where the edit has its stone.
#[must_use]
pub fn under_replaced_stones(edits: &[PinnedEdit], hm: &Heightmap) -> Vec<KeptShape> {
    let extent_m = f64::from(hm.cell_m) * f64::from(hm.size);
    let on_map = |v: f64| (0.0..=extent_m).contains(&v);
    let last: BTreeMap<&ObjectId, &PinnedEdit> =
        edits.iter().map(|edit| (&edit.id, edit)).collect();
    let mut found = EditedRocks::default();
    for edit in last.into_values().filter(|edit| !is_big_rock(&edit.id)) {
        let Override::Replaced { model } = &edit.edit else {
            continue;
        };
        let (x, y) = edit.generated_at;
        if !(is_big_model(model) && on_map(x) && on_map(y) && edit.generated_yaw.is_finite()) {
            continue;
        }
        let object = PlacedObject {
            id: Some(edit.id.clone()),
            model: model.clone(),
            x,
            y,
            yaw: edit.generated_yaw,
            scale: 1.0,
        };
        found.objects.tilts.push(reseat(&object, hm).tilt);
        found.objects.objects.push(object);
        found.big.push(true);
    }
    big_rock_shapes(&found)
}

/// What the big rocks of `rocks` keep free of plants: trees 1 m and bushes 0.5 m from the outline of each as it
/// lies, or 3 m around a model that is not a big rock and took the place of one. The stones keep nothing free.
#[must_use]
pub fn big_rock_shapes(rocks: &EditedRocks) -> Vec<KeptShape> {
    let leaning = &rocks.objects;
    leaning
        .objects
        .iter()
        .zip(&leaning.tilts)
        .zip(&rocks.big)
        .filter(|&(_, &big)| big)
        .map(|((object, &tilt), _)| {
            let at = (object.x, object.y);
            let model = rock_model(&object.model).filter(|m| BIG_ROCK_MODELS.contains(m));
            let (outline, trees_m, bushes_m) = match model {
                Some(model) => (
                    Outline::Ring {
                        outer: leaned_outline(model, at, object.yaw, object.scale, tilt).to_vec(),
                        holes: Vec::new(),
                    },
                    keep_free_m(KeepKind::Rock, Form::Tree),
                    keep_free_m(KeepKind::Rock, Form::Bush),
                ),
                None => (
                    Outline::Strip {
                        line: vec![at],
                        half_m: 0.0,
                    },
                    FOREIGN_FREE_M,
                    FOREIGN_FREE_M,
                ),
            };
            KeptShape {
                kind: KeepKind::Rock,
                outline,
                trees_m,
                bushes_m,
                crown_air_m: None,
                way: None,
            }
        })
        .collect()
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "a terrain height is far within f32"
)]
fn narrow(v: f64) -> f32 {
    v as f32
}
