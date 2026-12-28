// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of the buildings and the buildings wanted back (design 6.9): by id alone, never by model or place.
//!
//! A building's model and place depend on the plan, so the rule of [`crate::objects`] — the same model within 25 m — does
//! not suit them. An edit is taken out by its preset, as the power stage does with its poles, and matches by the
//! OpenStreetMap element alone: the model and the place an edit was pinned with say nothing of whether it still fits.
//!
//! What the plan and the placing do with the result is theirs: a [`UserSite::Put`] stands where the user put it before
//! anything else is placed, a [`UserSite::Gone`] building is not chosen, and a [`UserSite::Wanted`] one counts like a
//! landmark in choosing and placing. This module only says which building is which.

use std::collections::{BTreeMap, BTreeSet};

use super::{BUILDING_PRESET, BuildingId, Site};
use crate::flat::Point;
use crate::objects::{ObjectId, OrphanedEdit, Override, PinnedEdit, PlacedObject, orphan_object};

/// What the user decided of one building of OpenStreetMap.
#[derive(Debug, Clone, PartialEq)]
pub enum UserSite {
    /// It stands where the user put it, with this model and turn: moved, replaced, or both.
    Put {
        /// Where it stands, in map metres.
        at: Point,
        /// Its turn in radians clockwise from north.
        yaw: f64,
        /// The model it stands as.
        model: String,
    },
    /// The user took it away: it is not chosen.
    Gone,
    /// The user wants it back, though the plan would drop it: it counts like a landmark.
    Wanted,
}

/// What the user decided of the buildings, for the plan and the placing.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UserSites {
    /// The decision per building, by the element it comes from.
    pub by_id: BTreeMap<BuildingId, UserSite>,
    /// The moves and replacements of buildings that OpenStreetMap no longer has, in the order of their ids: they
    /// stand as objects of their own, as an edit of the objects does.
    pub orphans: Vec<OrphanedEdit>,
    /// The objects those orphans stand as ([`crate::objects::PlacedObject`]), in the order of `orphans`: an orphan
    /// whose model is in no archive is no object and is in [`UserSites::missing`] instead.
    pub orphan_objects: Vec<PlacedObject>,
    /// The buildings an edit puts a model on that is in no archive, and that model, in the order of their ids: the
    /// build reports them as missing and chooses those buildings anew. An orphan whose model is gone is in here too.
    pub missing: Vec<(BuildingId, String)>,
    /// The ids of the edits that name one part of a building rather than the building itself (design 6.5: the parts
    /// of a palace are objects of their own, and an edit of one says nothing about where the whole stands), in the
    /// order of their ids. They are told rather than dropped in silence; nothing of them is applied.
    pub unknown: Vec<ObjectId>,
    /// The ids of the edits that found their building, in the order of the ids: the ones that became a [`UserSite`].
    /// A deletion that found nothing is not among them, and a wish has an id of its own rather than an object.
    pub applied: Vec<ObjectId>,
}

/// Records that `building` stands as `model` at `at`, or that the model is in no archive and the building has to be
/// chosen anew.
fn put(
    found: &mut UserSites,
    exists: &dyn Fn(&str) -> bool,
    building: BuildingId,
    id: &ObjectId,
    at: Point,
    yaw: f64,
    model: &str,
) {
    if !exists(model) {
        found.missing.push((building, model.to_string()));
        return;
    }
    found.by_id.insert(
        building,
        UserSite::Put {
            at,
            yaw,
            model: model.to_string(),
        },
    );
    found.applied.push(id.clone());
}

/// The object an orphan stands as, or the model it names that is in no archive: then it is no object, and the build
/// reports the model as missing.
fn keep_orphan(
    found: &mut UserSites,
    exists: &dyn Fn(&str) -> bool,
    building: BuildingId,
    edit: &PinnedEdit,
) {
    let Some(object) = orphan_object(edit) else {
        return;
    };
    if exists(&object.model) {
        found.orphan_objects.push(object);
    } else {
        found.missing.push((building, object.model));
    }
}

/// The user's decisions of the buildings, out of the edits of the file and the wants for buildings that were dropped.
///
/// `edits` are the `[[object]]` entries of `edits/objects.toml`; those of other presets are left alone. `wanted` are
/// the objects of its `[[wanted]]` entries; a wish that is no building is left alone, as [`Site`] has none either.
/// `exists` says whether a model is in an archive of the game or of the project's mods, so that a building whose model
/// is gone is chosen anew rather than placed.
///
/// An edit of a building wins over a wish for it: what the user did to a building that was built counts, and the wish
/// has no effect. `sites` are the buildings OpenStreetMap has; a wanted building that is not among them stays in
/// [`UserSites::by_id`] as [`UserSite::Wanted`], for the build to warn that the building is not there any more.
///
/// An edit of one part of a building (a slot above 0, design 6.5) goes into [`UserSites::unknown`]: nothing of it can
/// be applied, and it is told rather than dropped in silence. The move or replacement of a building OpenStreetMap no
/// longer has is in [`UserSites::orphans`], and the object it stands as in [`UserSites::orphan_objects`], unless its
/// model is in no archive: then the model is reported in [`UserSites::missing`] and it is no object.
#[must_use]
pub fn user_sites(
    edits: &[PinnedEdit],
    wanted: &[ObjectId],
    sites: &[Site],
    exists: &dyn Fn(&str) -> bool,
) -> UserSites {
    let known: BTreeSet<BuildingId> = sites.iter().map(|site| site.id).collect();
    // a later edit of the same object replaces an earlier one, as in the file
    let mut by_object: BTreeMap<&ObjectId, &PinnedEdit> = BTreeMap::new();
    for edit in edits
        .iter()
        .filter(|edit| edit.id.preset == BUILDING_PRESET)
    {
        by_object.insert(&edit.id, edit);
    }
    let mut found = UserSites::default();
    for (&id, &edit) in &by_object {
        let Some(building) = BuildingId::named(id) else {
            continue;
        };
        if id.slot != 0 {
            // an edit of one part of a palace: it is told, and nothing of it is applied
            found.unknown.push(id.clone());
            continue;
        }
        match &edit.edit {
            Override::Deleted => {
                // a deletion of a building that OpenStreetMap no longer has has nothing to keep
                if known.contains(&building) {
                    found.by_id.insert(building, UserSite::Gone);
                    found.applied.push(id.clone());
                }
            }
            &Override::Moved { x, y, yaw } => {
                if known.contains(&building) {
                    put(
                        &mut found,
                        exists,
                        building,
                        id,
                        (x, y),
                        yaw,
                        &edit.generated_model,
                    );
                } else {
                    // moved: it stands as an object of its own where the user put it
                    found.orphans.push(OrphanedEdit {
                        id: id.clone(),
                        at: (x, y),
                    });
                    keep_orphan(&mut found, exists, building, edit);
                }
            }
            Override::Replaced { model } => {
                if known.contains(&building) {
                    // a replacement stands where the build had the building, as the pin records it
                    put(
                        &mut found,
                        exists,
                        building,
                        id,
                        edit.generated_at,
                        edit.generated_yaw,
                        model,
                    );
                } else {
                    found.orphans.push(OrphanedEdit {
                        id: id.clone(),
                        at: edit.generated_at,
                    });
                    keep_orphan(&mut found, exists, building, edit);
                }
            }
        }
    }
    for id in wanted {
        let Some(building) = BuildingId::of(id) else {
            continue;
        };
        found.by_id.entry(building).or_insert(UserSite::Wanted);
    }
    found
}
