// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The generated trees and rocks on the map: an index of them by the 256 m tiles of the fill (made once, when the build
//! arrives), the marks of the trees in view, and the pick of one tree. The marks and the pick come from the tiles
//! that touch the view, never from a walk over all trees.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use naves_core::fill::TILE_M;
use naves_core::objects::{ObjectId, PlacedObject};
use naves_core::render::MapLayer;
use naves_core::rocks::ROCK_PRESET;
use naves_core::vegetation::TREE_PRESET;

use super::NavesApp;
use super::edit::overlay::OverlayShape;
use super::layers;
use super::viewport::{ViewKind, WorldPoint};

/// A mark is drawn for every tree while the view shows fewer map metres than this in a pixel, and none above.
pub const MARK_BELOW_M_PER_PX: f64 = 2.0;

/// A tile of the fill: its column and row.
type Tile = (i32, i32);

/// The tile a map coordinate is in.
#[expect(
    clippy::cast_possible_truncation,
    reason = "clamped to a range that fits an i32"
)]
fn tile_of(v: f64) -> i32 {
    if v.is_finite() {
        (v / TILE_M).floor().clamp(-1.0e6, 1.0e6) as i32
    } else {
        0
    }
}

/// The side of the tiles that the ids of rocks name, in map metres.
const ROCK_ID_TILE_M: f64 = 32.0;

/// The trees or the rocks of a build by tile: the position of each in the build's list of them.
#[derive(Debug, Default)]
pub struct TreeIndex {
    /// The preset of the ids in the list, and the side of the tiles they name.
    ids: (&'static str, f64),
    tiles: BTreeMap<Tile, Vec<u32>>,
    /// How many times [`TreeIndex::find`] walked the whole list of trees.
    walks: AtomicUsize,
    /// What the last walks found: the id asked for and the position of the tree (`None`: it is not there, as for a
    /// removed tree that stays selected). The GUI asks for the selected tree on every frame, and a walk over
    /// 800 000 trees takes tens of milliseconds. The index is made again with every build, so the answers cannot
    /// outlive the list they were found in.
    walked: Mutex<Vec<(ObjectId, Option<u32>)>>,
}

/// How many answers of walks over the whole list an index remembers.
const REMEMBERED_WALKS: usize = 16;

impl TreeIndex {
    /// The index of `trees`, which the positions it hands out refer to.
    #[must_use]
    pub fn new(trees: &[PlacedObject]) -> Self {
        Self::of(trees, (TREE_PRESET, TILE_M))
    }

    /// The index of `rocks`, which the positions it hands out refer to.
    #[must_use]
    pub fn rocks(rocks: &[PlacedObject]) -> Self {
        Self::of(rocks, (ROCK_PRESET, ROCK_ID_TILE_M))
    }

    fn of(trees: &[PlacedObject], ids: (&'static str, f64)) -> Self {
        let mut tiles: BTreeMap<Tile, Vec<u32>> = BTreeMap::new();
        for (i, tree) in trees.iter().enumerate() {
            // more than u32::MAX trees do not fit a map
            if let Ok(i) = u32::try_from(i) {
                tiles
                    .entry((tile_of(tree.x), tile_of(tree.y)))
                    .or_default()
                    .push(i);
            }
        }
        Self {
            ids,
            tiles,
            walks: AtomicUsize::new(0),
            walked: Mutex::new(Vec::new()),
        }
    }

    /// The trees of `trees` inside the rectangle `(x0, y0)` to `(x1, y1)`, in map metres, by tile and in the order of
    /// the list within a tile. Only the tiles that touch the rectangle are looked at.
    pub fn within<'a>(
        &'a self,
        trees: &'a [PlacedObject],
        (x0, y0): (f64, f64),
        (x1, y1): (f64, f64),
    ) -> impl Iterator<Item = &'a PlacedObject> {
        let (low, high) = ((tile_of(x0), tile_of(y0)), (tile_of(x1), tile_of(y1)));
        (low.0..=high.0)
            .flat_map(move |column| self.tiles.range((column, low.1)..=(column, high.1)))
            .flat_map(|(_, found)| found.iter())
            .filter_map(|&i| trees.get(usize::try_from(i).ok()?))
            .filter(move |tree| tree.x >= x0 && tree.x <= x1 && tree.y >= y0 && tree.y <= y1)
    }

    /// The tree with the id `id`: first in the tile its id names and the tiles around it (an edit may have moved
    /// it a little), then, for one that went further, in the whole list.
    #[must_use]
    pub fn find<'a>(&self, trees: &'a [PlacedObject], id: &ObjectId) -> Option<&'a PlacedObject> {
        let (preset, id_tile_m) = self.ids;
        if id.preset != preset {
            return None;
        }
        let is_it = |tree: &&PlacedObject| tree.id.as_ref() == Some(id);
        if let Some((column, row)) = tile_of_id(id) {
            // the tile of the index that the middle of the id's tile is in
            let at = |v: i32| tile_of((f64::from(v) + 0.5) * id_tile_m);
            let (column, row) = (at(column), at(row));
            // an id from the project file may name any tile: the neighbours stop at the end of the range
            let columns = column.saturating_sub(1)..=column.saturating_add(1);
            let (first, last) = (row.saturating_sub(1), row.saturating_add(1));
            let near = columns.flat_map(|c| {
                self.tiles
                    .range((c, first)..=(c, last))
                    .flat_map(|(_, found)| found.iter())
            });
            let found = near
                .filter_map(|&i| trees.get(usize::try_from(i).ok()?))
                .find(is_it);
            if found.is_some() {
                return found;
            }
        }
        self.walk(trees, id)
    }

    /// The tree with the id `id` by a walk over the whole list, or what the last walk for the id found.
    fn walk<'a>(&self, trees: &'a [PlacedObject], id: &ObjectId) -> Option<&'a PlacedObject> {
        // a poisoned lock only means a panic elsewhere while it was held; the answers are still what they were
        let mut walked = self
            .walked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((_, position)) = walked.iter().find(|(known, _)| known == id) {
            return position.and_then(|i| trees.get(usize::try_from(i).ok()?));
        }
        self.walks.fetch_add(1, Ordering::Relaxed);
        let position = trees
            .iter()
            .position(|tree| tree.id.as_ref() == Some(id))
            .and_then(|i| u32::try_from(i).ok());
        if walked.len() >= REMEMBERED_WALKS {
            walked.clear();
        }
        walked.push((id.clone(), position));
        position.and_then(|i| trees.get(usize::try_from(i).ok()?))
    }

    /// How many times [`TreeIndex::find`] walked the whole list of trees.
    #[cfg(test)]
    pub fn whole_list_walks(&self) -> usize {
        self.walks.load(Ordering::Relaxed)
    }

    /// The tree nearest to `at` within `tolerance_m`.
    #[must_use]
    pub fn nearest<'a>(
        &'a self,
        trees: &'a [PlacedObject],
        at: (f64, f64),
        tolerance_m: f64,
    ) -> Option<&'a PlacedObject> {
        self.within(
            trees,
            (at.0 - tolerance_m, at.1 - tolerance_m),
            (at.0 + tolerance_m, at.1 + tolerance_m),
        )
        .map(|tree| ((tree.x - at.0).hypot(tree.y - at.1), tree))
        .filter(|(distance, _)| *distance <= tolerance_m)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, tree)| tree)
    }
}

/// The tile an id names: the feature of a tree is `<fill>:<tile x>:<tile y>`.
fn tile_of_id(id: &ObjectId) -> Option<Tile> {
    let mut parts = id.feature.rsplit(':');
    let row = parts.next()?.parse().ok()?;
    let column = parts.next()?.parse().ok()?;
    Some((column, row))
}

/// What the view shows of the trees, while it shows them.
pub struct TreeView {
    /// The south-west corner of the view in map metres.
    pub from: (f64, f64),
    /// The north-east corner of the view in map metres.
    pub to: (f64, f64),
    /// How many map metres a pixel covers.
    pub m_per_px: f64,
    /// How strongly the level of the layer is drawn (the others are faded).
    pub opacity: f32,
}

/// The radius of a mark in pixels: a tree crown of about 2 m, but never smaller than a visible dot or larger than
/// one that hides the ground.
const MARK_RADIUS_M: f64 = 2.0;

impl TreeView {
    /// The radius of a mark in pixels.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a radius of a few pixels fits an f32"
    )]
    pub fn mark_radius_px(&self) -> f32 {
        (MARK_RADIUS_M / self.m_per_px).clamp(1.0, 3.0) as f32
    }
}

impl NavesApp {
    /// The part of the map the trees are drawn and picked in: `None` while the layer is off or hidden with its
    /// level, the view is not closer than [`MARK_BELOW_M_PER_PX`] or the view shows nothing yet.
    #[must_use]
    pub(super) fn tree_view(&self) -> Option<TreeView> {
        let opacity = layers::visible(
            &self.panel,
            &self.levels,
            f32::from(self.prefs.map.fade_percent) / 100.0,
        )
        .into_iter()
        .find(|l| l.layer == MapLayer::Trees)?
        .opacity;
        // the marks are for the 2D map; the 3D view's focus is not a scale
        if self.views.active().kind() != ViewKind::Map {
            return None;
        }
        let focus = self.views.active().focus()?;
        let (width, height) = (
            f64::from(self.map_rect.width()),
            f64::from(self.map_rect.height()),
        );
        let shorter = width.min(height);
        if !(shorter.is_finite() && shorter > 0.0 && focus.span_m.is_finite()) {
            return None;
        }
        let m_per_px = focus.span_m / shorter;
        if m_per_px >= MARK_BELOW_M_PER_PX {
            return None;
        }
        let (half_x, half_y) = (width * m_per_px / 2.0, height * m_per_px / 2.0);
        Some(TreeView {
            from: (focus.center.x - half_x, focus.center.y - half_y),
            to: (focus.center.x + half_x, focus.center.y + half_y),
            m_per_px,
            opacity,
        })
    }

    /// The marks of the trees and rocks in view: one shape with a point each, nothing when none is in view.
    #[must_use]
    pub(super) fn tree_shapes(&self) -> Vec<OverlayShape> {
        let (Some(view), Some(generated)) = (self.tree_view(), self.generated_roads()) else {
            return Vec::new();
        };
        let points: Vec<WorldPoint> = self
            .tree_index
            .within(&generated.vegetation, view.from, view.to)
            .chain(
                self.rock_index
                    .within(&generated.rocks.objects, view.from, view.to),
            )
            .map(|tree| WorldPoint {
                x: tree.x,
                y: tree.y,
            })
            .collect();
        if points.is_empty() {
            return Vec::new();
        }
        vec![OverlayShape::Trees {
            points,
            radius_px: view.mark_radius_px(),
            opacity: view.opacity,
        }]
    }

    /// The tree or rock with the id `id` of the last build.
    #[must_use]
    pub(super) fn marked(&self, id: &ObjectId) -> Option<PlacedObject> {
        let generated = self.generated_roads()?;
        self.tree_index
            .find(&generated.vegetation, id)
            .or_else(|| self.rock_index.find(&generated.rocks.objects, id))
            .cloned()
    }
}
