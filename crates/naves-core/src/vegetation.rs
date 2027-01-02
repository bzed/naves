// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Vegetation: trees, bushes and hedges on the map (design 9).

use std::collections::BTreeMap;

use serde::Serialize;

use tree_line::TreeLineFrom;

pub mod bands;
pub mod belt;
pub mod cliffs;
pub mod edits;
pub mod fills;
pub mod floor;
pub mod forest;
pub mod measured;
pub mod mountain;
pub mod region;
pub mod stands;
pub mod tags;
pub mod tree_line;

/// Whether the vegetation stage runs in a build (the default of `naves_export::generate::Stages`).
/// On since 2026-12-25 (maintainer decision). With it off a build makes the objects, ground classes, terrain and
/// report keys it made without the stage (a test pins a digest of them).
pub const VEGETATION_ENABLED: bool = true;

/// The preset of the ids of trees, bushes and hedge plants (`veg/<fill id>:<tile x>:<tile y>/<slot>`).
pub const TREE_PRESET: &str = "veg";

/// What the vegetation stage did: the numbers of `report.json`'s `vegetation` section.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct VegetationReport {
    /// The trees, bushes and hedge plants placed.
    pub trees: usize,
    /// [`VegetationReport::trees`] per square kilometre of the map (map metres).
    pub per_km2: f64,
    /// How many came from each preset (`forest`, `undergrowth`, `hedge`, ...), by the preset's id (a row or a single
    /// tree of a species counts for `tree_row` or `single_tree`).
    pub by_fill: BTreeMap<String, usize>,
    /// How many stand in each altitude band, by the band's upper edge (`below_800m`); `above` for none.
    pub by_band: BTreeMap<String, usize>,
    /// The share of the map's ground cells that are forest, 0 to 1.
    pub forest_share: f64,
    /// The share of the plants that belong to the forest (the forest, its edge, the undergrowth, the tree groups) and
    /// stand where OpenStreetMap gives the forest a leaf type, 0 to 1. Hedges, parks and rows in such a forest do not
    /// count.
    pub typed_by_osm: f64,
    /// The share of the plants whose leaf type the altitude band decided: `1 - typed_by_osm`, or 0 without plants.
    pub typed_by_band: f64,
    /// How many hedges, rows and single trees moved with the line beside them.
    pub followers_moved: usize,
    /// How many hedges, rows and single trees lost a part or all of themselves for want of a free place.
    pub followers_dropped: usize,
    /// Where the longest dropped run began (map metres), `None` when nothing was dropped.
    pub followers_dropped_site: Option<(f64, f64)>,
    /// How many forest cells closed over a line that the build moved or left out.
    pub line_gap_cells: usize,
    /// How many ground cells the earthwork turned to rock or grass.
    pub earthwork_cells: usize,
    /// How many ground cells of a cliff turned to rock.
    pub cliff_cells: usize,
    /// The share of the forest cells whose density comes from measured tree cover, 0 to 1.
    pub density_measured_share: f64,
    /// Per file of `sources.tree_cover`, by its path as listed, the share of the forest cells where it is the first
    /// file with a measurement. Counted before the smoothing, so the shares need not add up to
    /// `density_measured_share`.
    pub density_by_source: BTreeMap<String, f64>,
    /// The real height of the tree line that the bands follow, in metres; `None` for bands without trees.
    pub tree_line_m: Option<f64>,
    /// What the tree line was taken from; `None` for bands without trees.
    pub tree_line_from: Option<TreeLineFrom>,
    /// The real height of the highest measured trees, in metres, where the build moved the tree line to it.
    pub tree_limit_m: Option<f64>,
    /// The line that the sizes of the trees follow, in real metres, where it lies below the tree line of the bands: the
    /// highest measured trees (the alpine profile only).
    pub size_line_m: Option<f64>,
}
