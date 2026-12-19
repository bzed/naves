// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The user's edits of generated trees, followed across rebuilds (design 9.3).
//!
//! The semantics are those of [`crate::objects::apply_overrides`] with a tighter reach: an edit takes the tree
//! with its id when that tree stands within [`TREE_MATCH_M`] of where the edit was made, else the nearest tree of the
//! same model within that reach that no other edit took. An edit that finds no tree is kept as an object of its own
//! (moved, replaced) or clears every generated tree within reach of its place (deleted), and is reported.
//! The lookup is a grid of 8 m buckets, so a thousand edits on a million trees look at a few thousand of them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::objects::{GeneratedObject, ObjectId, OrphanedEdit, Override, PinnedEdit, PlacedObject};

/// An edit finds its tree within this distance of where the edit was made, in map metres.
pub const TREE_MATCH_M: f64 = 3.0;
/// The side of a bucket of the lookup grid, in map metres (more than [`TREE_MATCH_M`], so that the nine buckets
/// around a place hold everything within reach).
const BUCKET_M: f64 = 8.0;

/// Where a tree of the edited list comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeOrigin {
    /// The generated tree at this index, as generated.
    Generated(usize),
    /// The generated tree at this index, moved by the user.
    Moved(usize),
    /// The generated tree at this index, with another model.
    Replaced(usize),
    /// An edit that found no tree, kept as an object of its own.
    Orphan,
}

/// The trees after the edits, and where each comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct EditedTrees {
    /// The trees: the generated ones in their order, then the orphans in the order of their ids.
    pub objects: Vec<PlacedObject>,
    /// The origin of each of `objects`.
    pub origins: Vec<TreeOrigin>,
    /// The edits that found no tree, in the order of their ids (a deletion included).
    pub orphans: Vec<OrphanedEdit>,
}

type Bucket = (i64, i64);

fn bucket_of(at: (f64, f64)) -> Bucket {
    // a float to a bucket number: the truncation is the point, a place outside the range is clamped
    #[expect(clippy::cast_possible_truncation, reason = "a bucket number")]
    let cell = |v: f64| (v / BUCKET_M).floor() as i64;
    (cell(at.0), cell(at.1))
}

fn distance(object: &PlacedObject, at: (f64, f64)) -> f64 {
    (object.x - at.0).hypot(object.y - at.1)
}

/// Applies the edits to the generated trees; see the module description.
///
/// Gives back the trees (a tree whose edit deleted it is gone) and the edits that found no tree.
#[must_use]
pub fn apply_tree_edits(
    generated: Vec<GeneratedObject>,
    edits: &[PinnedEdit],
) -> (Vec<PlacedObject>, Vec<OrphanedEdit>) {
    let trees: Vec<PlacedObject> = generated
        .into_iter()
        .map(|o| PlacedObject {
            id: Some(o.id),
            model: o.model,
            x: o.x,
            y: o.y,
            yaw: o.yaw,
            scale: o.scale,
        })
        .collect();
    let edited = edit_trees(&trees, edits);
    (edited.objects, edited.orphans)
}

/// The trees near an edit, by bucket: only the buckets around an edit are filled.
fn grid_near_edits(
    trees: &[PlacedObject],
    by_id: &BTreeMap<&ObjectId, &PinnedEdit>,
) -> HashMap<Bucket, Vec<usize>> {
    let wanted: HashSet<Bucket> = by_id
        .values()
        .flat_map(|edit| {
            let (bx, by) = bucket_of(edit.generated_at);
            (-1..=1).flat_map(move |dx| {
                (-1..=1).map(move |dy| (bx.saturating_add(dx), by.saturating_add(dy)))
            })
        })
        .collect();
    let mut grid: HashMap<Bucket, Vec<usize>> = HashMap::new();
    if !wanted.is_empty() {
        for (index, tree) in trees.iter().enumerate() {
            let bucket = bucket_of((tree.x, tree.y));
            if wanted.contains(&bucket) {
                grid.entry(bucket).or_default().push(index);
            }
        }
    }
    grid
}

/// The trees that stay, with the edits applied: the ones in `cleared` and the deleted ones are gone.
fn apply_assigned(
    trees: &[PlacedObject],
    assigned: &BTreeMap<usize, &PinnedEdit>,
    cleared: &BTreeSet<usize>,
) -> (Vec<PlacedObject>, Vec<TreeOrigin>) {
    let mut objects = Vec::with_capacity(trees.len());
    let mut origins = Vec::with_capacity(trees.len());
    for (index, tree) in trees.iter().enumerate() {
        if cleared.contains(&index) {
            continue;
        }
        let mut tree = tree.clone();
        let mut origin = TreeOrigin::Generated(index);
        if let Some(edit) = assigned.get(&index) {
            match &edit.edit {
                Override::Deleted => continue,
                Override::Moved { x, y, yaw } => {
                    (tree.x, tree.y, tree.yaw) = (*x, *y, *yaw);
                    origin = TreeOrigin::Moved(index);
                }
                Override::Replaced { model } => {
                    tree.model.clone_from(model);
                    // the scale was made for the old model
                    tree.scale = 1.0;
                    origin = TreeOrigin::Replaced(index);
                }
            }
        }
        objects.push(tree);
        origins.push(origin);
    }
    (objects, origins)
}

/// The edits that took no tree: a moved or replaced one is appended to `objects` as an object of its own, a deleted
/// one only reported.
fn keep_orphans(
    by_id: &BTreeMap<&ObjectId, &PinnedEdit>,
    taken: &BTreeSet<&ObjectId>,
    objects: &mut Vec<PlacedObject>,
    origins: &mut Vec<TreeOrigin>,
) -> Vec<OrphanedEdit> {
    let mut orphans = Vec::new();
    for (&id, &edit) in by_id {
        if taken.contains(id) {
            continue;
        }
        let object = match &edit.edit {
            Override::Deleted => None,
            Override::Moved { x, y, yaw } => Some(PlacedObject {
                id: None,
                model: edit.generated_model.clone(),
                x: *x,
                y: *y,
                yaw: *yaw,
                scale: 1.0,
            }),
            Override::Replaced { model } => Some(PlacedObject {
                id: None,
                model: model.clone(),
                x: edit.generated_at.0,
                y: edit.generated_at.1,
                yaw: edit.generated_yaw,
                scale: 1.0,
            }),
        };
        orphans.push(OrphanedEdit {
            id: id.clone(),
            at: object.as_ref().map_or(edit.generated_at, |o| (o.x, o.y)),
        });
        if let Some(object) = object {
            objects.push(object);
            origins.push(TreeOrigin::Orphan);
        }
    }
    orphans
}

/// [`apply_tree_edits`] on trees that are borrowed, with the origin of every result (the vegetation stage needs it
/// to keep the heights and tilts in step). A tree without an id is never taken by id.
#[must_use]
pub fn edit_trees(trees: &[PlacedObject], edits: &[PinnedEdit]) -> EditedTrees {
    // a later edit of the same tree replaces an earlier one
    let mut by_id: BTreeMap<&ObjectId, &PinnedEdit> = BTreeMap::new();
    for edit in edits {
        by_id.insert(&edit.id, edit);
    }
    let grid = grid_near_edits(trees, &by_id);
    // every tree within reach of a place, in the order of the list
    let near = |at: (f64, f64)| -> Vec<(usize, f64)> {
        let (bx, by) = bucket_of(at);
        let mut found = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                let key = (bx.saturating_add(dx), by.saturating_add(dy));
                for &index in grid.get(&key).map_or(&[][..], Vec::as_slice) {
                    if let Some(tree) = trees.get(index) {
                        let d = distance(tree, at);
                        if d <= TREE_MATCH_M {
                            found.push((index, d));
                        }
                    }
                }
            }
        }
        found.sort_by_key(|&(index, _)| index);
        found
    };

    // the edit each tree takes: first by id
    let mut assigned: BTreeMap<usize, &PinnedEdit> = BTreeMap::new();
    let mut taken: BTreeSet<&ObjectId> = BTreeSet::new();
    let mut candidates: BTreeMap<&ObjectId, Vec<(usize, f64)>> = BTreeMap::new();
    for (&id, &edit) in &by_id {
        let found = near(edit.generated_at);
        let same_model = |index: usize| {
            trees
                .get(index)
                .is_some_and(|t| t.model == edit.generated_model)
        };
        let by_name = found.iter().find(|&&(index, _)| {
            same_model(index) && trees.get(index).and_then(|t| t.id.as_ref()) == Some(id)
        });
        if let Some(&(index, _)) = by_name {
            assigned.insert(index, edit);
            taken.insert(id);
        } else {
            candidates.insert(
                id,
                found.into_iter().filter(|&(i, _)| same_model(i)).collect(),
            );
        }
    }
    // then by place: every pair of an untaken edit and a free tree of its model, nearest first
    let mut pairs: Vec<(f64, &ObjectId, Option<&ObjectId>, usize)> = Vec::new();
    for (&id, found) in &candidates {
        for &(index, d) in found {
            if !assigned.contains_key(&index) {
                let tree_id = trees.get(index).and_then(|t| t.id.as_ref());
                pairs.push((d, id, tree_id, index));
            }
        }
    }
    pairs.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then_with(|| a.1.cmp(b.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| a.3.cmp(&b.3))
    });
    for (_, id, _, index) in pairs {
        if taken.contains(id) || assigned.contains_key(&index) {
            continue;
        }
        if let Some(&edit) = by_id.get(id) {
            assigned.insert(index, edit);
            taken.insert(id);
        }
    }

    // the trees an orphaned deletion clears
    let mut cleared: BTreeSet<usize> = BTreeSet::new();
    for (&id, &edit) in &by_id {
        if !taken.contains(id) && edit.edit == Override::Deleted {
            cleared.extend(
                near(edit.generated_at)
                    .into_iter()
                    .map(|(index, _)| index)
                    .filter(|index| !assigned.contains_key(index)),
            );
        }
    }

    let (mut objects, mut origins) = apply_assigned(trees, &assigned, &cleared);
    let orphans = keep_orphans(&by_id, &taken, &mut objects, &mut origins);
    EditedTrees {
        objects,
        origins,
        orphans,
    }
}
