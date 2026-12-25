// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of rocks (design 5.8): followed by place like the edits of trees
//! ([`crate::vegetation::edits`]). A moved or replaced rock is seated anew where it is.

use super::place::{LEAN_DEG, leaned_outline};
use super::{BIG_ROCK_MODELS, Rock, rock_model};
use crate::fill::Form;
use crate::heightmap::Heightmap;
use crate::objects::{Leaning, ObjectId, OrphanedEdit, PinnedEdit, PlacedObject, Tilt};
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

/// Applies `edits` (those of rocks of one kind) to `rocks`, see [`crate::vegetation::edits::edit_trees`]. Heights
/// are taken from `hm`, the finished terrain. A rock that an edit puts off the map, or at a number that is not
/// finite, is not built.
#[must_use]
pub fn apply_rock_edits(rocks: &[Rock], edits: &[PinnedEdit], hm: &Heightmap) -> EditedRocks {
    let generated: Vec<PlacedObject> = rocks.iter().map(object_of).collect();
    let edited = edit_trees(&generated, edits);
    let extent_m = f64::from(hm.cell_m) * f64::from(hm.size);
    let on_map = |v: f64| (0.0..=extent_m).contains(&v);
    let mut out = EditedRocks {
        orphans: edited.orphans,
        applied: edited.applied,
        ..EditedRocks::default()
    };
    for (object, origin) in edited.objects.into_iter().zip(&edited.origins) {
        if !(on_map(object.x) && on_map(object.y) && object.yaw.is_finite()) {
            // an orphan is already listed
            if let (Some(id), false) = (&object.id, matches!(origin, TreeOrigin::Orphan)) {
                out.applied.retain(|a| a != id);
                out.orphans.push(OrphanedEdit {
                    id: id.clone(),
                    at: (0.0, 0.0),
                });
            }
            continue;
        }
        let seat = match *origin {
            TreeOrigin::Generated(i) => rocks.get(i).map(|r| r.seat),
            TreeOrigin::Moved(_) | TreeOrigin::Replaced(_) | TreeOrigin::Orphan => None,
        }
        .unwrap_or_else(|| reseat(&object, hm));
        out.objects.objects.push(object);
        out.objects.zeros_m.push(narrow(seat.zero_m));
        out.objects.tilts.push(seat.tilt);
    }
    out
}

/// Whether `object` is a big rock: by its id, and by its model where an edit left it without one.
pub(super) fn is_big(object: &PlacedObject) -> bool {
    object.id.as_ref().map_or_else(
        || rock_model(&object.model).is_some_and(|m| BIG_ROCK_MODELS.contains(m)),
        is_big_rock,
    )
}

/// What the big rocks of `rocks` keep free of plants: trees 1 m and bushes 0.5 m from the outline of each as it
/// lies, or 3 m around a model that is not a big rock and took the place of one. The stones keep nothing free.
#[must_use]
pub fn big_rock_shapes(rocks: &Leaning) -> Vec<KeptShape> {
    rocks
        .objects
        .iter()
        .zip(&rocks.tilts)
        .filter(|(object, _)| is_big(object))
        .map(|(object, &tilt)| {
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
