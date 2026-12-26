// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The choice between the model and the box of an object in the 3D view, and which models have to be loaded for it.
//! Everything here is on the CPU and runs in every frame: an instance without a model costs nothing.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use crate::camera::Camera;
use crate::gpu::NEAR_M;
use crate::objects::{Marks, ObjectKey, ObjectSet, visible_tiles};

/// A box whose longest side is shorter than this on the screen keeps its box: its model would not be seen.
pub const MIN_PIXELS: f64 = 12.0;

/// The triangles of the models that one frame may draw.
pub const TRIANGLE_BUDGET: u64 = 10_000_000;

/// What one frame draws as models, and which models it needs for that.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chosen {
    /// Set and instance (its index in the instances of that set): the marked ones first, then the nearest.
    pub drawn: Vec<(usize, usize)>,
    /// Every model that is loaded or should be, each one once, the most urgent first.
    pub wanted: Vec<Arc<str>>,
}

/// One instance that may be drawn as its model.
struct Candidate<'a> {
    /// The set it is in.
    set: usize,
    /// Where it is in the instances of that set.
    index: usize,
    /// Metres from the eye to the nearest point of its box, at least [`NEAR_M`].
    distance: f64,
    /// The longest side of its box on the map, in metres.
    longest: f64,
    /// The model that is drawn for it.
    model: &'a Arc<str>,
}

impl Candidate<'_> {
    /// How long the longest side of the box is on the screen, in pixels.
    fn pixels(&self, height: f64, half_fov: f64) -> f64 {
        self.longest * height / (2.0 * half_fov * self.distance)
    }
}

/// Which instances of `sets` are drawn as their model, and which models have to be loaded for that.
///
/// `size` is the picture in pixels, `triangles` says how many triangles a model has and answers [`None`] for one that
/// is not loaded, and `budget` is how many triangles this frame may draw. The selected and the hovered instances come
/// first and are drawn whatever their size and the budget, but their triangles leave less room for the others. Then
/// the nearest come first, ties by set and instance, until the budget is used up; what is not loaded stays a box and is
/// wanted. A box that is too small for its model and not marked is neither drawn nor wanted. The first loaded model that
/// does not fit any more is wanted as well and ends the walk: the library drops the models that are not wanted, so
/// without it nothing behind would be drawn, and it would be loaded again and again.
#[must_use]
pub fn choose_models(
    camera: &Camera,
    size: (u32, u32),
    sets: &[ObjectSet],
    marks: &Marks,
    triangles: &dyn Fn(&str) -> Option<u64>,
    budget: u64,
) -> Chosen {
    let height = f64::from(size.1);
    let half_fov = (camera.fov_y / 2.0).tan();
    if !camera.eye.is_finite()
        || !camera.yaw.is_finite()
        || !camera.pitch.is_finite()
        || !half_fov.is_finite()
        || half_fov <= 0.0
        || size.0 == 0
        || height <= 0.0
    {
        return Chosen::default();
    }
    let aspect = f64::from(size.0) / height;
    let pointed: BTreeSet<&ObjectKey> = marks.selected.iter().chain(marks.hovered.iter()).collect();
    let mut marked: Vec<Candidate<'_>> = Vec::new();
    let mut rest: Vec<Candidate<'_>> = Vec::new();
    for (set, group) in sets.iter().enumerate() {
        if !group.is_drawn() {
            continue;
        }
        let tiles = group.objects.tiles();
        let seen = visible_tiles(camera, aspect, tiles);
        for tile in seen.iter().filter_map(|&at| tiles.get(at)) {
            for (index, instance, (lo, hi)) in group.objects.with_model(tile) {
                if !group.has(instance) || marks.hidden.as_ref() == Some(&instance.key) {
                    continue;
                }
                let Some(model) = instance.model.as_ref() else {
                    continue;
                };
                let nearest = camera.eye.clamp(lo, hi);
                let candidate = Candidate {
                    set,
                    index,
                    distance: (nearest - camera.eye).length().max(NEAR_M),
                    longest: (hi - lo).max_element(),
                    model,
                };
                if pointed.contains(&instance.key) {
                    marked.push(candidate);
                } else if candidate.pixels(height, half_fov) >= MIN_PIXELS {
                    rest.push(candidate);
                }
            }
        }
    }
    marked.sort_by(nearest_first);
    rest.sort_by(nearest_first);
    let mut chosen = Chosen::default();
    let mut listed: HashSet<&str> = HashSet::new();
    let mut used = 0_u64;
    for candidate in &marked {
        if let Some(count) = triangles(candidate.model) {
            used = used.saturating_add(count);
            chosen.drawn.push((candidate.set, candidate.index));
        }
        want(&mut chosen.wanted, &mut listed, candidate.model);
    }
    for candidate in &rest {
        want(&mut chosen.wanted, &mut listed, candidate.model);
        let Some(count) = triangles(candidate.model) else {
            continue;
        };
        if used.saturating_add(count) > budget {
            break;
        }
        used = used.saturating_add(count);
        chosen.drawn.push((candidate.set, candidate.index));
    }
    chosen
}

/// The nearest first, ties by set and instance.
fn nearest_first(one: &Candidate<'_>, other: &Candidate<'_>) -> Ordering {
    one.distance
        .total_cmp(&other.distance)
        .then(one.set.cmp(&other.set))
        .then(one.index.cmp(&other.index))
}

/// Adds `model` to `wanted` if it is not in there yet.
fn want<'a>(wanted: &mut Vec<Arc<str>>, listed: &mut HashSet<&'a str>, model: &'a Arc<str>) {
    if listed.insert(model) {
        wanted.push(Arc::clone(model));
    }
}
