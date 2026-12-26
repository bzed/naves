// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The ground class of every map cell. This module decides; `naves-export` only draws the result.

use std::path::{Path, PathBuf};

use rayon::prelude::*;

use naves_formats::osm::OsmData;

use crate::edits::{EditsError, GroundEdits, apply_ground_edits};
use crate::heightmap::{Heightmap, MapGeo, Sample};
use crate::landcover::{LandCover, LandCoverError, snow_line_overrides, surface_of};
use crate::osm::{LandPolygon, OsmLand, land_from};
use crate::osmcopy::{CopyError, project_data};
use crate::project::Project;
use crate::projection::ProjectionError;

pub mod osm_ground;

pub use self::osm_ground::{
    GROUND_TAGS, MAX_SPECIES_NAMES, osm_ground_class, osm_ground_polygons, osm_leaf, osm_species,
    species_key,
};

/// Slope in degrees above which ground counts as rock.
pub(crate) const ROCK_SLOPE_DEG: f32 = 35.0;

/// Largest side of a [`SurfaceGrid`] in cells.
const MAX_GRID_SIZE: u32 = 8192;

/// The step an edge width is stored in, in map metres.
pub const EDGE_STEP_M: f64 = 0.125;

/// The edge width of `metres` in steps of [`EDGE_STEP_M`]: rounded, and clamped to what a `u8` holds. NaN and a
/// negative width are 0, a hard edge.
#[must_use]
pub fn edge_units(metres: f64) -> u8 {
    if metres.is_nan() || metres <= 0.0 {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded and clamped to the range of a u8"
    )]
    let units = (metres / EDGE_STEP_M)
        .round()
        .clamp(0.0, f64::from(u8::MAX)) as u8;
    units
}

/// The ground surfaces.
///
/// Each class has a ground material of its own (one per climate, design 5.1); a terrain tile has four material
/// slots, so every tile picks the four classes it has the most of and draws the rest with their nearest of those
/// (`naves_export::layers::tile_palette`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SurfaceClass {
    /// Grass.
    Grass,
    /// Rock and bare ground.
    Rock,
    /// The floor of a conifer forest.
    ForestConifer,
    /// Soil: fields, bare ground, water beds.
    Soil,
    /// Tarmac: the ground of a paved lot.
    Tarmac,
    /// Meadow and flowers: a drawn meadow or village green.
    Meadow,
    /// The ground under scrub.
    Scrub,
    /// Farmland: a field, stubble.
    Farmland,
    /// The ground of an orchard or a vineyard.
    Orchard,
    /// The floor of a deciduous forest.
    ForestDeciduous,
    /// The ground of a settlement: a village, a farmyard, an industrial area.
    Settlement,
    /// The bed of a lake, a river or a reservoir.
    WaterBed,
    /// Snow and ice.
    Snow,
    /// Sand: a beach, a desert.
    Sand,
}

impl SurfaceClass {
    /// Every class, in a fixed order: of two classes with the same share of a tile, the one that comes first here
    /// keeps its material slot.
    pub const ALL: [SurfaceClass; 14] = [
        SurfaceClass::Grass,
        SurfaceClass::Rock,
        SurfaceClass::ForestConifer,
        SurfaceClass::Soil,
        SurfaceClass::Tarmac,
        SurfaceClass::Meadow,
        SurfaceClass::Scrub,
        SurfaceClass::Farmland,
        SurfaceClass::Orchard,
        SurfaceClass::ForestDeciduous,
        SurfaceClass::Settlement,
        SurfaceClass::WaterBed,
        SurfaceClass::Snow,
        SurfaceClass::Sand,
    ];

    /// The colour the class has on the satellite image and in the surface overlay. Tarmac has the average colour of
    /// its texture (`en_tarmac_old_ca`, the `AVGC` tag of the PAA).
    #[must_use]
    pub const fn rgb(self) -> [u8; 3] {
        match self {
            SurfaceClass::Grass => [0x4a, 0x7a, 0x3a],
            SurfaceClass::Rock => [0x8a, 0x87, 0x80],
            SurfaceClass::ForestConifer => [0x2e, 0x4d, 0x2a],
            SurfaceClass::Soil => [0x7a, 0x68, 0x4e],
            SurfaceClass::Tarmac => [66, 68, 70],
            SurfaceClass::Meadow => [0x62, 0x8c, 0x46],
            SurfaceClass::Scrub => [0x5c, 0x6e, 0x42],
            SurfaceClass::Farmland => [0x9a, 0x8a, 0x5c],
            SurfaceClass::Orchard => [0x4f, 0x78, 0x38],
            SurfaceClass::ForestDeciduous => [0x46, 0x62, 0x30],
            SurfaceClass::Settlement => [0x8a, 0x80, 0x72],
            SurfaceClass::WaterBed => [0x3f, 0x55, 0x58],
            SurfaceClass::Snow => [0xe8, 0xe8, 0xea],
            SurfaceClass::Sand => [0xd8, 0xc4, 0x96],
        }
    }

    /// The stable lowercase name of the class, for `build/report.json` and the findings.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            SurfaceClass::Grass => "grass",
            SurfaceClass::Rock => "rock",
            SurfaceClass::ForestConifer => "forest_conifer",
            SurfaceClass::Soil => "soil",
            SurfaceClass::Tarmac => "tarmac",
            SurfaceClass::Meadow => "meadow",
            SurfaceClass::Scrub => "scrub",
            SurfaceClass::Farmland => "farmland",
            SurfaceClass::Orchard => "orchard",
            SurfaceClass::ForestDeciduous => "forest_deciduous",
            SurfaceClass::Settlement => "settlement",
            SurfaceClass::WaterBed => "water_bed",
            SurfaceClass::Snow => "snow",
            SurfaceClass::Sand => "sand",
        }
    }

    /// The class whose [`SurfaceClass::id`] is `id`, the inverse of that method; `None` for a name that is no
    /// class id.
    #[must_use]
    pub fn from_id(id: &str) -> Option<SurfaceClass> {
        SurfaceClass::ALL.into_iter().find(|class| class.id() == id)
    }

    /// A short name for legends.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            SurfaceClass::Grass => "Grass",
            SurfaceClass::Rock => "Rock",
            SurfaceClass::ForestConifer => "Forest conifer",
            SurfaceClass::Soil => "Soil",
            SurfaceClass::Tarmac => "Tarmac",
            SurfaceClass::Meadow => "Meadow",
            SurfaceClass::Scrub => "Scrub",
            SurfaceClass::Farmland => "Farmland",
            SurfaceClass::Orchard => "Orchard",
            SurfaceClass::ForestDeciduous => "Forest deciduous",
            SurfaceClass::Settlement => "Settlement",
            SurfaceClass::WaterBed => "Water bed",
            SurfaceClass::Snow => "Snow",
            SurfaceClass::Sand => "Sand",
        }
    }
}

/// A class per map cell, south row first.
///
/// Each cell also holds the width of the soft band it fades into its neighbours with (in steps of [`EDGE_STEP_M`],
/// 0 is a hard edge) and a bit that says whether someone edited it.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceGrid {
    /// Cells per side.
    pub size: u32,
    /// Side of a cell in metres.
    pub cell_m: f64,
    cells: Vec<SurfaceClass>,
    edges: Vec<u8>,
    /// One bit per cell, in words of 64.
    edited: Vec<u64>,
    /// The same for the cells under water; empty until the first is marked.
    under_water: Vec<u64>,
}

impl SurfaceGrid {
    /// A grid whose cell (`col`, `row`) has the class `f(col, row)`; row 0 is the southern row. Every cell is hard
    /// and unedited.
    #[must_use]
    pub fn from_fn(
        size: u32,
        cell_m: f64,
        f: impl Fn(u32, u32) -> SurfaceClass + Sync,
    ) -> SurfaceGrid {
        let expected = usize::try_from(size).unwrap_or(0).pow(2);
        let cells = (0..size)
            .into_par_iter()
            .flat_map_iter(|row| {
                let f = &f;
                (0..size).map(move |col| f(col, row))
            })
            .collect::<Vec<_>>();
        debug_assert_eq!(cells.len(), expected);
        SurfaceGrid::from_cells(size, cell_m, cells)
    }

    /// A grid of the classes `cells`, row by row; every cell is hard and unedited.
    fn from_cells(size: u32, cell_m: f64, cells: Vec<SurfaceClass>) -> SurfaceGrid {
        let count = cells.len();
        SurfaceGrid {
            size,
            cell_m,
            cells,
            edges: vec![0; count],
            edited: vec![0; count.div_ceil(64)],
            under_water: Vec::new(),
        }
    }

    /// The class at the map position (`x`, `y`) in metres from the south-west corner: the nearest cell,
    /// clamped to the map.
    #[must_use]
    pub fn at(&self, x: f64, y: f64) -> SurfaceClass {
        let (col, row) = self.cell_at(x, y);
        self.cell_index(col, row)
            .and_then(|index| self.class_of(index))
            .unwrap_or(SurfaceClass::Grass)
    }

    /// The cell whose centre is nearest to the map position (`x`, `y`) in metres, as `(column, row)`: the cell
    /// [`SurfaceGrid::at`] reads, clamped to the map.
    #[must_use]
    pub fn cell_at(&self, x: f64, y: f64) -> (u32, u32) {
        let side = usize::try_from(self.size).unwrap_or(0);
        let last = side.saturating_sub(1);
        let index = |v: f64| {
            let cell = (v / self.cell_m).floor();
            if cell.is_nan() || cell <= 0.0 {
                0
            } else {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "positive and clamped to the grid below"
                )]
                let c = cell.min(f64::from(MAX_GRID_SIZE)) as usize;
                c.min(last)
            }
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "clamped to a grid of at most 8192 cells a side"
        )]
        let (col, row) = (index(x) as u32, index(y) as u32);
        (col, row)
    }

    /// The position of the cell (`col`, `row`) in [`SurfaceGrid`]'s own row-major arrays, or `None` when the cell
    /// is off the grid.
    #[must_use]
    pub fn cell_index(&self, col: u32, row: u32) -> Option<usize> {
        if col >= self.size || row >= self.size {
            return None;
        }
        let side = usize::try_from(self.size).ok()?;
        Some(usize::try_from(row).ok()? * side + usize::try_from(col).ok()?)
    }

    /// The class of the cell at `index`, or `None` when the index is off the grid.
    #[must_use]
    pub fn class_of(&self, index: usize) -> Option<SurfaceClass> {
        self.cells.get(index).copied()
    }

    /// Gives the cell at `index` the class `class`; an index off the grid does nothing.
    pub fn set_class(&mut self, index: usize, class: SurfaceClass) {
        if let Some(cell) = self.cells.get_mut(index) {
            *cell = class;
        }
    }

    /// The edge width of the cell at `index` in steps of [`EDGE_STEP_M`]; 0 (hard) when the index is off the grid.
    #[must_use]
    pub fn edge_of(&self, index: usize) -> u8 {
        self.edges.get(index).copied().unwrap_or(0)
    }

    /// Gives the cell at `index` the edge width `units`; an index off the grid does nothing.
    pub fn set_edge(&mut self, index: usize, units: u8) {
        if let Some(edge) = self.edges.get_mut(index) {
            *edge = units;
        }
    }

    /// Gives every cell the edge width `units`.
    pub fn fill_edge(&mut self, units: u8) {
        self.edges.fill(units);
    }

    /// Whether the cell at `index` was edited; `false` when the index is off the grid.
    #[must_use]
    pub fn is_edited(&self, index: usize) -> bool {
        self.bit(index)
            .is_some_and(|(word, mask)| (word & mask) != 0)
    }

    /// Marks the cell at `index` as edited; an index off the grid does nothing.
    pub fn mark_edited(&mut self, index: usize) {
        if let Some((word, bit)) = self.bit_mut(index) {
            *word |= bit;
        }
    }

    /// Marks the cell at `index` as unedited; an index off the grid does nothing.
    pub fn clear_edited(&mut self, index: usize) {
        if let Some((word, bit)) = self.bit_mut(index) {
            *word &= !bit;
        }
    }

    /// Whether the cell at `index` was marked as ground under water; `false` when the index is off the grid.
    #[must_use]
    pub fn is_under_water(&self, index: usize) -> bool {
        self.under_water
            .get(index / 64)
            .is_some_and(|word| word & (1_u64 << (index % 64)) != 0)
    }

    /// Marks the cell at `index` as ground under water, whose class has to show on its tile; an index off the grid does
    /// nothing.
    pub fn mark_under_water(&mut self, index: usize) {
        if index >= self.cells.len() {
            return;
        }
        if self.under_water.is_empty() {
            self.under_water = vec![0; self.cells.len().div_ceil(64)];
        }
        if let Some(word) = self.under_water.get_mut(index / 64) {
            *word |= 1_u64 << (index % 64);
        }
    }

    /// The word and the mask [`SurfaceGrid::edited`] keeps the bit of the cell at `index` in.
    fn bit(&self, index: usize) -> Option<(u64, u64)> {
        if index >= self.cells.len() {
            return None;
        }
        let (word, bit) = (index / 64, index % 64);
        self.edited.get(word).map(|word| (*word, 1_u64 << bit))
    }

    /// [`SurfaceGrid::bit`] for a write.
    fn bit_mut(&mut self, index: usize) -> Option<(&mut u64, u64)> {
        if index >= self.cells.len() {
            return None;
        }
        let (word, bit) = (index / 64, index % 64);
        self.edited.get_mut(word).map(|word| (word, 1_u64 << bit))
    }
}

/// The cells of one row of a [`SurfaceGrid`] that an area covers: the columns `from..to`, the end exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSpan {
    /// The row, 0 being the southern one.
    pub row: u32,
    /// The first column.
    pub from: u32,
    /// The column after the last one.
    pub to: u32,
}

impl SurfaceGrid {
    /// Paints `class` on every cell whose centre lies inside the polygon: inside the `outer` ring and in none of the
    /// `holes`, as [`lot::contains`](crate::lot::contains) says (each ring even-odd on its own, so a ring that crosses
    /// itself fills each of its loops, a hole outside the outer ring does nothing and overlapping holes leave the
    /// union empty). Rings are closed implicitly. Parts off the map are clipped; a ring with a coordinate that is not
    /// finite paints nothing at all.
    pub fn fill_polygon(
        &mut self,
        outer: &[(f64, f64)],
        holes: &[Vec<(f64, f64)>],
        class: SurfaceClass,
    ) {
        for span in self.polygon_spans(outer, holes) {
            self.paint_span(span, class);
        }
    }

    /// The cells [`SurfaceGrid::fill_polygon`] paints, one span per covered run of a row: the rows come in order and
    /// the spans of one row neither overlap nor touch.
    #[must_use]
    pub fn polygon_spans(&self, outer: &[(f64, f64)], holes: &[Vec<(f64, f64)>]) -> Vec<RowSpan> {
        if std::iter::once(outer)
            .chain(holes.iter().map(Vec::as_slice))
            .any(|ring| ring.iter().any(|p| !p.0.is_finite() || !p.1.is_finite()))
        {
            return Vec::new();
        }
        let outer_edges = ring_edges(outer);
        let hole_edges: Vec<Vec<Edge>> = holes.iter().map(|h| ring_edges(h)).collect();
        let side = usize::try_from(self.size).unwrap_or(0);
        let cell_m = self.cell_m;
        let Some((first_row, end_row)) = row_range(&outer_edges, cell_m, side) else {
            return Vec::new();
        };
        let mut crossings: Vec<f64> = Vec::new();
        let mut spans: Vec<RowSpan> = Vec::new();
        for row in first_row..end_row {
            let mut cut: Vec<(usize, usize)> = hole_edges
                .iter()
                .flat_map(|edges| row_spans(edges, row, cell_m, side, &mut crossings))
                .collect();
            cut.sort_unstable();
            // the holes' union as disjoint spans
            let mut merged: Vec<(usize, usize)> = Vec::new();
            for (from, to) in cut {
                match merged.last_mut() {
                    Some(last) if from <= last.1 => last.1 = last.1.max(to),
                    _ => merged.push((from, to)),
                }
            }
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for (from, to) in row_spans(&outer_edges, row, cell_m, side, &mut crossings) {
                let mut at = from;
                for &(hole_from, hole_to) in &merged {
                    if hole_to <= at || hole_from >= to {
                        continue;
                    }
                    push_run(&mut runs, at, hole_from.min(to));
                    at = at.max(hole_to);
                }
                push_run(&mut runs, at, to);
            }
            push_spans(&mut spans, row, runs);
        }
        spans
    }

    /// The cell indices of `span`; empty for a span that does not fit the platform's `usize`.
    fn span_cells(&self, span: RowSpan) -> std::ops::Range<usize> {
        let side = usize::try_from(self.size).unwrap_or(0);
        let start = |col: u32| -> Option<usize> {
            usize::try_from(span.row)
                .ok()?
                .checked_mul(side)?
                .checked_add(usize::try_from(col).ok()?)
        };
        match (start(span.from), start(span.to)) {
            (Some(from), Some(to)) => from..to,
            _ => 0..0,
        }
    }

    /// Paints the cells `from..to` of the row of `span`.
    fn paint_span(&mut self, span: RowSpan, class: SurfaceClass) {
        let range = self.span_cells(span);
        if let Some(cells) = self.cells.get_mut(range) {
            cells.fill(class);
        }
    }

    /// Makes the cells of `span` hard (edge width 0) and unedited: what a path or a road bed paints over is no
    /// edit any more.
    fn harden_span(&mut self, span: RowSpan) {
        let range = self.span_cells(span);
        for index in range.clone() {
            self.clear_edited(index);
        }
        if let Some(edges) = self.edges.get_mut(range) {
            edges.fill(0);
        }
    }

    /// Paints `class` on every cell whose centre lies within half of `width_m` of the polyline `line`
    /// (map metres). A line thinner than a cell paints a trace one cell wide. Parts outside the map are
    /// clipped; a line with fewer than two points, or a number that is not finite, paints nothing.
    pub fn stroke(&mut self, line: &[(f64, f64)], width_m: f64, class: SurfaceClass) {
        for span in self.stroke_spans(line, width_m) {
            self.paint_span(span, class);
        }
    }

    /// [`SurfaceGrid::stroke`], and makes the cells it paints hard: their edge width becomes 0 and their edited mark is cleared.
    pub fn stroke_hard(&mut self, line: &[(f64, f64)], width_m: f64, class: SurfaceClass) {
        for span in self.stroke_spans(line, width_m) {
            self.paint_span(span, class);
            self.harden_span(span);
        }
    }

    /// The cells [`SurfaceGrid::stroke`] paints, one span per covered run of a row: the rows come in order and the
    /// spans of one row neither overlap nor touch, also where two segments of the line cover the same cells.
    #[must_use]
    pub fn stroke_spans(&self, line: &[(f64, f64)], width_m: f64) -> Vec<RowSpan> {
        let side = usize::try_from(self.size).unwrap_or(0);
        if line.len() < 2
            || side == 0
            || !width_m.is_finite()
            || line.iter().any(|p| !p.0.is_finite() || !p.1.is_finite())
        {
            return Vec::new();
        }
        let reach = (width_m / 2.0).max(self.cell_m / 2.0);
        let last = side.saturating_sub(1);
        let index = |metres: f64| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a cell index from a position clamped to the grid"
            )]
            let cell = (metres / self.cell_m)
                .floor()
                .clamp(0.0, f64::from(MAX_GRID_SIZE)) as usize;
            cell.min(last)
        };
        let centre = |cell: usize| {
            let cell = u32::try_from(cell).map_or(f64::MAX, f64::from);
            (cell + 0.5) * self.cell_m
        };
        let map_end = self.cell_m * f64::from(self.size);
        // Each segment covers a convex capsule, so on one row its covered cell centres form one run: find it per
        // segment and row within the segment's own box, then merge the runs of all segments per row.
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        for pair in line.windows(2) {
            let [from, to] = pair else { continue };
            let (lo_x, hi_x) = (from.0.min(to.0) - reach, from.0.max(to.0) + reach);
            let (lo_y, hi_y) = (from.1.min(to.1) - reach, from.1.max(to.1) + reach);
            if hi_x < 0.0 || hi_y < 0.0 || lo_x > map_end || lo_y > map_end {
                continue;
            }
            let (dx, dy) = (to.0 - from.0, to.1 - from.1);
            let length2 = dx * dx + dy * dy;
            for row in index(lo_y)..=index(hi_y) {
                let py = centre(row);
                let covered = |col: usize| {
                    let px = centre(col);
                    let along = if length2 > 0.0 {
                        (((px - from.0) * dx + (py - from.1) * dy) / length2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    (px - from.0 - along * dx).hypot(py - from.1 - along * dy) <= reach
                };
                let cols = index(lo_x)..=index(hi_x);
                if let Some(first) = cols.clone().find(|&col| covered(col))
                    && let Some(last) = cols.rev().find(|&col| covered(col))
                {
                    runs.push((row, first, last + 1));
                }
            }
        }
        runs.sort_unstable();
        let mut spans: Vec<RowSpan> = Vec::new();
        let mut row_runs: Vec<(usize, usize)> = Vec::new();
        let mut current: Option<usize> = None;
        for (row, from, to) in runs {
            if current != Some(row) {
                if let Some(done) = current {
                    push_spans(&mut spans, done, std::mem::take(&mut row_runs));
                }
                current = Some(row);
            }
            row_runs.push((from, to));
        }
        if let Some(done) = current {
            push_spans(&mut spans, done, row_runs);
        }
        spans
    }
}

/// Appends the run `from..to` of a row to `runs`, unless it is empty.
fn push_run(runs: &mut Vec<(usize, usize)>, from: usize, to: usize) {
    if to > from {
        runs.push((from, to));
    }
}

/// Appends the spans of the runs of `row` to `spans`, merged so that they neither overlap nor touch.
fn push_spans(spans: &mut Vec<RowSpan>, row: usize, mut runs: Vec<(usize, usize)>) {
    runs.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (from, to) in runs {
        match merged.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    let Ok(row) = u32::try_from(row) else {
        return;
    };
    for (from, to) in merged {
        if let (Ok(from), Ok(to)) = (u32::try_from(from), u32::try_from(to)) {
            spans.push(RowSpan { row, from, to });
        }
    }
}

/// Cells per side of the [`SurfaceGrid`] of a map with `terrain_size` heightmap vertices:
/// `min(terrain_size * 4, 8192)`.
#[must_use]
pub fn surface_grid_size(terrain_size: u32) -> u32 {
    terrain_size.saturating_mul(4).min(MAX_GRID_SIZE)
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "heights and sizes are far inside the f32 range"
    )]
    let v = v as f32;
    v
}

/// Where the procedural ground turns to bare rock and to snow, in map metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundLimits {
    /// Above this height bare ground takes over from grass.
    pub grass: f32,
    /// Above this height snow covers the ground.
    pub snow: f32,
}

impl GroundLimits {
    /// The lines of a project: its `[ground]` settings in real metres, times `scale.height`. The snow line of the
    /// climate stands in while the project leaves it out.
    #[must_use]
    pub fn of(project: &Project) -> GroundLimits {
        GroundLimits {
            grass: narrow(project.ground.grass_line_m * project.scale.height),
            snow: narrow(project.ground.snow_line(project.climate) * project.scale.height),
        }
    }
}

/// Snow above the snow line, rock on slopes above 35° and above `limits.grass` metres of map height, else grass.
#[must_use]
pub fn procedural_class(sample: &Sample, limits: GroundLimits) -> SurfaceClass {
    if sample.height > limits.snow {
        SurfaceClass::Snow
    } else if sample.slope_deg() > ROCK_SLOPE_DEG || sample.height > limits.grass {
        SurfaceClass::Rock
    } else {
        SurfaceClass::Grass
    }
}

/// Cells per side and cell size in metres of the [`SurfaceGrid`] of a heightmap.
fn grid_geometry(hm: &Heightmap) -> (u32, f64) {
    let size = surface_grid_size(hm.size);
    let map_size_m = f64::from(hm.size) * f64::from(hm.cell_m);
    (size, map_size_m / f64::from(size.max(1)))
}

/// The ground from slope and altitude alone.
#[must_use]
pub fn procedural_grid(hm: &Heightmap, limits: GroundLimits) -> SurfaceGrid {
    let (size, cell_m) = grid_geometry(hm);
    SurfaceGrid::from_fn(size, cell_m, |col, row| {
        let x = (f64::from(col) + 0.5) * cell_m;
        let y = (f64::from(row) + 0.5) * cell_m;
        procedural_class(&hm.sample(x, y), limits)
    })
}

/// Errors deciding the ground.
#[derive(Debug, thiserror::Error)]
pub enum SurfaceError {
    /// A land cover file cannot be read.
    #[error(transparent)]
    LandCover(#[from] LandCoverError),
    /// The project's OSM data cannot be loaded.
    #[error(transparent)]
    Copy(#[from] CopyError),
    /// A map position or an OSM point cannot be converted to or from latitude and longitude.
    #[error(transparent)]
    Projection(#[from] ProjectionError),
    /// The ground edits of `edits/ground.toml` cannot be read or used.
    #[error("edits/ground.toml cannot be used: {0}")]
    Edits(#[from] EditsError),
}

/// The data that decides the ground; each part is optional.
#[derive(Debug, Clone, Copy, Default)]
pub struct SurfaceSources<'a> {
    /// ESA `WorldCover` classes: the complete base.
    pub land_cover: Option<&'a LandCover>,
    /// The OpenStreetMap water beds, which come before every ground area.
    pub osm: Option<&'a OsmLand>,
    /// The other OpenStreetMap areas and the class their tags give them (design 5.2), in the order they were read in
    /// (ways first, then relations, each by id). Where they overlap, the smallest area decides; of two equal areas,
    /// the one that comes first.
    pub osm_ground: &'a [(LandPolygon, SurfaceClass)],
}

/// The decided ground and how much of it no source covered.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceBuild {
    /// The class of every map cell.
    pub grid: SurfaceGrid,
    /// Share of the cells (0 to 1) that neither OSM nor land cover decided, and that the slope and altitude
    /// rules decided instead. Only counted when a land cover source was given, else 0.
    pub uncovered_share: f64,
}

/// Cells between two points of the latitude and longitude lattice.
const LATTICE_STEP: u32 = 16;

/// Latitude and longitude of the cell centres, from a coarse lattice of exact conversions that is
/// interpolated: over a few tens of metres the conversion is linear to well below a millimetre.
pub(crate) struct GeoLattice {
    side: usize,
    points: Vec<(f64, f64)>,
}

impl GeoLattice {
    pub(crate) fn new(
        project: &Project,
        size: u32,
        cell_m: f64,
    ) -> Result<GeoLattice, SurfaceError> {
        let points_per_side = size / LATTICE_STEP + 2;
        let step_m = f64::from(LATTICE_STEP) * cell_m;
        let rows: Vec<Result<Vec<(f64, f64)>, SurfaceError>> = (0..points_per_side)
            .into_par_iter()
            .map(|lattice_row| {
                // One projection per row: it is cheap to build and not shared.
                let geo = MapGeo::new(project)?;
                (0..points_per_side)
                    .map(|lattice_col| {
                        Ok(geo.to_geo(
                            f64::from(lattice_col) * step_m,
                            f64::from(lattice_row) * step_m,
                        )?)
                    })
                    .collect()
            })
            .collect();
        let mut points = Vec::new();
        for row in rows {
            points.extend(row?);
        }
        Ok(GeoLattice {
            side: usize::try_from(points_per_side).unwrap_or(0),
            points,
        })
    }

    /// Latitude and longitude of the centre of cell (`col`, `row`).
    pub(crate) fn at(&self, col: u32, row: u32) -> Option<(f64, f64)> {
        let locate = |cell: u32| {
            let u = (f64::from(cell) + 0.5) / f64::from(LATTICE_STEP);
            (usize::try_from(cell / LATTICE_STEP).ok(), u - u.floor())
        };
        let ((lattice_col, frac_x), (lattice_row, frac_y)) = (locate(col), locate(row));
        let (lattice_col, lattice_row) = (lattice_col?, lattice_row?);
        let point = |c: usize, r: usize| self.points.get(r * self.side + c).copied();
        let sw = point(lattice_col, lattice_row)?;
        let se = point(lattice_col + 1, lattice_row)?;
        let nw = point(lattice_col, lattice_row + 1)?;
        let ne = point(lattice_col + 1, lattice_row + 1)?;
        let mix =
            |p: (f64, f64), q: (f64, f64), t: f64| (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
        Some(mix(mix(sw, se, frac_x), mix(nw, ne, frac_x), frac_y))
    }
}

/// `v` as an index in `0..=max`; NaN counts as 0.
fn clamp_to(v: f64, max: usize) -> usize {
    if v.is_nan() || v <= 0.0 {
        0
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "positive, and clamped to max below"
        )]
        let i = v.min(f64::from(u32::MAX)) as usize;
        i.min(max)
    }
}

/// The edges of a ring, closed (a zero-length closing edge crosses no row).
fn ring_edges(ring: &[(f64, f64)]) -> Vec<Edge> {
    let mut edges: Vec<Edge> = ring
        .windows(2)
        .filter_map(|pair| match *pair {
            [a, b] => Some((a, b)),
            _ => None,
        })
        .collect();
    if let (Some(&first), Some(&last)) = (ring.first(), ring.last()) {
        edges.push((last, first));
    }
    edges
}

/// The rows `first..end` (cell indices on a grid of `side` cells) whose centre lies within the vertical extent of
/// `edges`; `None` if the extent is not a number.
fn row_range(edges: &[Edge], cell_m: f64, side: usize) -> Option<(usize, usize)> {
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for &((_, ya), (_, yb)) in edges {
        low = low.min(ya.min(yb));
        high = high.max(ya.max(yb));
    }
    if !(low.is_finite() && high.is_finite()) {
        return None;
    }
    Some((
        clamp_to((low / cell_m - 0.5).ceil(), side),
        clamp_to((high / cell_m - 0.5).ceil(), side),
    ))
}

/// The columns `from..to` of row `row` whose centre lies inside the area that `edges` enclose, even-odd over all of
/// them: the scanline that [`SurfaceGrid::fill_polygon`] (one ring at a time) and the land-cover layer (all rings of a
/// polygon at once) share. `crossings` is scratch space.
fn row_spans(
    edges: &[Edge],
    row: usize,
    cell_m: f64,
    side: usize,
    crossings: &mut Vec<f64>,
) -> Vec<(usize, usize)> {
    #[expect(clippy::cast_precision_loss, reason = "row indices are below 2^13")]
    let y = (row as f64 + 0.5) * cell_m;
    crossings.clear();
    for &((xa, ya), (xb, yb)) in edges {
        if (ya <= y) != (yb <= y) {
            crossings.push(xa + (y - ya) / (yb - ya) * (xb - xa));
        }
    }
    crossings.sort_by(f64::total_cmp);
    crossings
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|&[x0, x1]| {
            let from = clamp_to((x0 / cell_m - 0.5).ceil(), side);
            let to = clamp_to((x1 / cell_m - 0.5).ceil(), side);
            (to > from).then_some((from, to))
        })
        .collect()
}

/// A polygon edge in map metres, from one (x, y) point to the next.
type Edge = ((f64, f64), (f64, f64));

/// The water beds of OSM as a class and priority per cell.
struct OsmLayer {
    size: usize,
    priority: Vec<u8>,
    class: Vec<SurfaceClass>,
}

impl OsmLayer {
    /// Fills every polygon once, with an even-odd scanline per cell row; a cell keeps the highest
    /// priority, and among equal priorities the polygon that comes first.
    fn new(
        project: &Project,
        land: &OsmLand,
        size: u32,
        cell_m: f64,
    ) -> Result<OsmLayer, SurfaceError> {
        let cells_per_side = usize::try_from(size).unwrap_or(0);
        let mut layer = OsmLayer {
            size: cells_per_side,
            priority: vec![0; cells_per_side * cells_per_side],
            class: vec![SurfaceClass::Grass; cells_per_side * cells_per_side],
        };
        let geo = MapGeo::new(project)?;
        for polygon in &land.polygons {
            let mut edges: Vec<Edge> = Vec::new();
            for ring in std::iter::once(&polygon.outer).chain(&polygon.holes) {
                let points = ring
                    .iter()
                    .map(|&(lat, lon)| geo.to_map(lat, lon))
                    .collect::<Result<Vec<_>, _>>()?;
                edges.extend(points.windows(2).filter_map(|w| match *w {
                    [a, b] => Some((a, b)),
                    _ => None,
                }));
            }
            layer.fill(&edges, polygon, cell_m);
        }
        Ok(layer)
    }

    fn fill(&mut self, edges: &[Edge], polygon: &LandPolygon, cell_m: f64) {
        let Some((first_row, end_row)) = row_range(edges, cell_m, self.size) else {
            return;
        };
        let mut crossings: Vec<f64> = Vec::new();
        for row in first_row..end_row {
            for (from, to) in row_spans(edges, row, cell_m, self.size, &mut crossings) {
                for col in from..to {
                    let at = row * self.size + col;
                    if let (Some(p), Some(c)) = (self.priority.get_mut(at), self.class.get_mut(at))
                        && polygon.priority > *p
                    {
                        *p = polygon.priority;
                        *c = polygon.class;
                    }
                }
            }
        }
    }

    fn at(&self, col: u32, row: u32) -> Option<SurfaceClass> {
        let at = usize::try_from(row).ok()? * self.size + usize::try_from(col).ok()?;
        (self.priority.get(at).copied()? > 0)
            .then(|| self.class.get(at).copied())
            .flatten()
    }
}

/// The ground areas of OpenStreetMap as a class per cell: among the areas that cover a cell the smallest decides, and
/// of two equal areas the one that was read first.
pub(crate) struct GroundLayer<T: Copy> {
    size: usize,
    filled: Vec<bool>,
    class: Vec<T>,
}

impl<T: Copy> GroundLayer<T> {
    /// Projects and sorts the areas, then paints them: `None` when there is no area at all.
    pub(crate) fn new(
        project: &Project,
        areas: &[(LandPolygon, T)],
        size: u32,
        cell_m: f64,
        unpainted: T,
    ) -> Result<Option<GroundLayer<T>>, SurfaceError> {
        if areas.is_empty() {
            return Ok(None);
        }
        let cells = usize::try_from(size).unwrap_or(0);
        let mut layer = GroundLayer {
            size: cells,
            filled: vec![false; cells * cells],
            class: vec![unpainted; cells * cells],
        };
        let geo = MapGeo::new(project)?;
        let mut projected: Vec<ProjectedArea<T>> = Vec::new();
        for (polygon, class) in areas {
            let mut rings: Vec<Vec<(f64, f64)>> = Vec::new();
            for ring in std::iter::once(&polygon.outer).chain(&polygon.holes) {
                let points = ring
                    .iter()
                    .map(|&(lat, lon)| geo.to_map(lat, lon))
                    .collect::<Result<Vec<_>, _>>()?;
                rings.push(points);
            }
            let area = rings.first().map_or(0.0, |outer| ring_area(outer));
            // a ring that is not a number cannot be the smallest: it goes last
            let key = if area.is_finite() {
                area
            } else {
                f64::INFINITY
            };
            projected.push((key, *class, rings));
        }
        // stable: of two equal areas the one that was read first stays first
        projected.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, class, rings) in projected {
            layer.paint(&rings, class, cell_m);
        }
        Ok(Some(layer))
    }

    /// Paints `class` on the cells that no area painted yet, inside the rings as a whole (even-odd over all of them).
    fn paint(&mut self, rings: &[Vec<(f64, f64)>], class: T, cell_m: f64) {
        let edges: Vec<Edge> = rings
            .iter()
            .flat_map(|points| points.windows(2))
            .filter_map(|pair| match *pair {
                [a, b] => Some((a, b)),
                _ => None,
            })
            .collect();
        let Some((first_row, end_row)) = row_range(&edges, cell_m, self.size) else {
            return;
        };
        let mut crossings: Vec<f64> = Vec::new();
        for row in first_row..end_row {
            for (from, to) in row_spans(&edges, row, cell_m, self.size, &mut crossings) {
                for col in from..to {
                    let at = row * self.size + col;
                    if self.filled.get(at).copied().unwrap_or(true) {
                        continue;
                    }
                    if let (Some(flag), Some(cell)) =
                        (self.filled.get_mut(at), self.class.get_mut(at))
                    {
                        *flag = true;
                        *cell = class;
                    }
                }
            }
        }
    }

    pub(crate) fn at(&self, col: u32, row: u32) -> Option<T> {
        let (col, row) = (usize::try_from(col).ok()?, usize::try_from(row).ok()?);
        if col >= self.size || row >= self.size {
            return None;
        }
        let at = row * self.size + col;
        self.filled
            .get(at)
            .copied()
            .unwrap_or(false)
            .then(|| self.class.get(at).copied())
            .flatten()
    }
}

/// One ground area in map metres: the area of its outer ring, its class and its rings (the outer one first).
type ProjectedArea<T> = (f64, T, Vec<Vec<(f64, f64)>>);

/// The area a closed ring encloses in map metres squared.
pub(crate) fn ring_area(ring: &[(f64, f64)]) -> f64 {
    let mut twice = 0.0;
    for pair in ring.windows(2) {
        let [(x0, y0), (x1, y1)] = pair else {
            continue;
        };
        twice += x0 * y1 - x1 * y0;
    }
    (twice / 2.0).abs()
}

/// Decides the ground of every map cell, first answer wins:
///
/// 1. an OSM water bed (inside a hole of an area it does not count);
/// 2. an OSM ground area (design 5.2), the smallest that covers the cell — a rock area (`natural=bare_rock`,
///    `scree`, `shingle`) above the snow line is snow;
/// 3. the `WorldCover` class at the cell — except for bare ground, grassland and moss above the snow line, which
///    are snow ([`snow_line_overrides`]: the land cover is summer data);
/// 4. the slope and altitude rules ([`procedural_class`]): this counts in [`SurfaceBuild::uncovered_share`]
///    when a land cover source was given.
///
/// Slope and altitude do not override real data: grassland on a steep slope stays grass, and a drawn meadow above
/// the snow line stays a meadow.
///
/// # Errors
///
/// [`SurfaceError::Projection`] if a position cannot be converted.
pub fn build_surfaces(
    project: &Project,
    hm: &Heightmap,
    sources: &SurfaceSources<'_>,
) -> Result<SurfaceBuild, SurfaceError> {
    let _span = tracing::debug_span!("fn.surface.build_surfaces").entered();
    let (size, cell_m) = grid_geometry(hm);
    let limits = GroundLimits::of(project);
    let osm = sources
        .osm
        .map(|land| OsmLayer::new(project, land, size, cell_m))
        .transpose()?;
    let ground = GroundLayer::new(
        project,
        sources.osm_ground,
        size,
        cell_m,
        SurfaceClass::Grass,
    )?;
    let lattice = sources
        .land_cover
        .map(|_| GeoLattice::new(project, size, cell_m))
        .transpose()?;

    let rows: Vec<(Vec<SurfaceClass>, u32)> = (0..size)
        .into_par_iter()
        .map(|row| {
            let mut uncovered = 0_u32;
            let classes = (0..size)
                .map(|col| {
                    if let Some(class) = osm.as_ref().and_then(|layer| layer.at(col, row)) {
                        return class;
                    }
                    let above_snow_line = || {
                        let x = (f64::from(col) + 0.5) * cell_m;
                        let y = (f64::from(row) + 0.5) * cell_m;
                        hm.sample(x, y).height > limits.snow
                    };
                    if let Some(class) = ground.as_ref().and_then(|layer| layer.at(col, row)) {
                        if class == SurfaceClass::Rock && above_snow_line() {
                            return SurfaceClass::Snow;
                        }
                        return class;
                    }
                    if let (Some(land_cover), Some(lattice)) = (sources.land_cover, &lattice)
                        && let Some((lat, lon)) = lattice.at(col, row)
                        && let Some(code) = land_cover.class_code(lat, lon)
                        && let Some(class) = surface_of(code, project.climate)
                    {
                        if snow_line_overrides(code) && above_snow_line() {
                            return SurfaceClass::Snow;
                        }
                        return class;
                    }
                    if sources.land_cover.is_some() {
                        uncovered += 1;
                    }
                    let x = (f64::from(col) + 0.5) * cell_m;
                    let y = (f64::from(row) + 0.5) * cell_m;
                    procedural_class(&hm.sample(x, y), limits)
                })
                .collect();
            (classes, uncovered)
        })
        .collect();

    let mut cells = Vec::with_capacity(rows.iter().map(|(r, _)| r.len()).sum());
    let mut uncovered = 0_u64;
    for (classes, count) in rows {
        cells.extend(classes);
        uncovered += u64::from(count);
    }
    let total = f64::from(size) * f64::from(size);
    #[expect(
        clippy::cast_precision_loss,
        reason = "at most 2^26 cells, exact in f64"
    )]
    let uncovered_share = if total > 0.0 {
        uncovered as f64 / total
    } else {
        0.0
    };
    let mut grid = SurfaceGrid::from_cells(size, cell_m, cells);
    grid.fill_edge(edge_units(project.ground.edge_m));
    Ok(SurfaceBuild {
        grid,
        uncovered_share,
    })
}

/// The class that OpenStreetMap decides for every cell of a grid of `size` cells of `cell_m` metres, `None` where no
/// OSM area covers it: the water beds of `osm` first, then the smallest ground area of `areas` (the same layers and
/// order as [`build_surfaces`]). Row by row, south row first.
///
/// # Errors
///
/// [`SurfaceError::Projection`] if a position cannot be converted.
pub(crate) fn osm_decided_classes(
    project: &Project,
    osm: Option<&OsmLand>,
    areas: &[(LandPolygon, SurfaceClass)],
    size: u32,
    cell_m: f64,
) -> Result<Vec<Option<SurfaceClass>>, SurfaceError> {
    let water = osm
        .map(|land| OsmLayer::new(project, land, size, cell_m))
        .transpose()?;
    let ground = GroundLayer::new(project, areas, size, cell_m, SurfaceClass::Grass)?;
    let rows: Vec<Vec<Option<SurfaceClass>>> = (0..size)
        .into_par_iter()
        .map(|row| {
            (0..size)
                .map(|col| {
                    water
                        .as_ref()
                        .and_then(|layer| layer.at(col, row))
                        .or_else(|| ground.as_ref().and_then(|layer| layer.at(col, row)))
                })
                .collect()
        })
        .collect();
    Ok(rows.into_iter().flatten().collect())
}

/// The payload of the smallest area that covers every cell of a grid of `size` cells of `cell_m` metres (of two equal
/// areas the one that comes first), `T::default()` where no area covers it. Row by row, south row first.
///
/// # Errors
///
/// [`SurfaceError::Projection`] if a position cannot be converted.
pub(crate) fn osm_painted<T: Copy + Default>(
    project: &Project,
    areas: &[(LandPolygon, T)],
    size: u32,
    cell_m: f64,
) -> Result<Vec<T>, SurfaceError> {
    Ok(
        match GroundLayer::new(project, areas, size, cell_m, T::default())? {
            Some(layer) => layer.class,
            None => vec![T::default(); usize::try_from(size).unwrap_or(0).pow(2)],
        },
    )
}

/// The land cover and OSM data of a project, read for the window of its map.
#[derive(Debug, Clone, Default)]
pub struct LoadedSources {
    /// The land cover, if the project lists files.
    pub land_cover: Option<LandCover>,
    /// The OSM areas, if the project lists files.
    pub osm: Option<OsmLand>,
    /// The OSM ground areas of the climate and their classes, in the order they were read in.
    pub osm_ground: Vec<(LandPolygon, SurfaceClass)>,
}

impl LoadedSources {
    /// Reads the land cover and OSM files of `project` (relative to `project_dir`) for the window of the
    /// whole map plus a margin of 100 m. `progress` gets a short line before each file group.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::Copy`] when the project's OpenStreetMap copy is missing, does not cover the map or cannot
    /// be read (the message names `naves osm import` where that is the fix), [`SurfaceError::LandCover`] naming
    /// the first land cover file that cannot be read, or [`SurfaceError::Projection`].
    pub fn open(
        project: &Project,
        project_dir: &Path,
        progress: &dyn Fn(&str),
    ) -> Result<LoadedSources, SurfaceError> {
        if !project.sources.osm.is_empty() {
            progress("Reading the OpenStreetMap data");
        }
        let data = project_data(project_dir, project)?;
        Self::open_with(project, project_dir, progress, data.as_deref())
    }

    /// As [`LoadedSources::open`], with the project's OSM data already loaded (see
    /// [`project_data`]): a build loads it once for the surfaces and the roads.
    ///
    /// # Errors
    ///
    /// [`SurfaceError::LandCover`] or [`SurfaceError::Projection`].
    pub fn open_with(
        project: &Project,
        project_dir: &Path,
        progress: &dyn Fn(&str),
        data: Option<&OsmData>,
    ) -> Result<LoadedSources, SurfaceError> {
        let window = MapGeo::new(project)?.window(SOURCE_MARGIN_M)?;
        let resolve = |files: &[PathBuf]| -> Vec<PathBuf> {
            files.iter().map(|p| project_dir.join(p)).collect()
        };
        let land_cover = if project.sources.land_cover.is_empty() {
            None
        } else {
            progress("Reading the land cover");
            Some(LandCover::open(
                &resolve(&project.sources.land_cover),
                window,
            )?)
        };
        let osm = data.map(|data| land_from(data, window));
        let osm_ground = osm
            .as_ref()
            .map_or_else(Vec::new, |land| osm_ground_polygons(land, project.climate));
        Ok(LoadedSources {
            land_cover,
            osm,
            osm_ground,
        })
    }

    /// The sources as [`build_surfaces`] takes them.
    #[must_use]
    pub fn as_sources(&self) -> SurfaceSources<'_> {
        SurfaceSources {
            land_cover: self.land_cover.as_ref(),
            osm: self.osm.as_ref(),
            osm_ground: &self.osm_ground,
        }
    }
}

/// Margin around the map in metres in which land cover and OSM data are read.
const SOURCE_MARGIN_M: f64 = crate::osmcopy::READ_MARGIN_M;

/// Applies the ground edits of `edits/ground.toml` to the decided `grid`: what the user painted on top of the
/// ground OpenStreetMap and the land cover gave (see [`apply_ground_edits`]).
///
/// # Errors
///
/// [`SurfaceError::Edits`] when the file exists but cannot be read or holds no usable edit.
fn apply_ground_file(
    project: &Project,
    project_dir: &Path,
    grid: &mut SurfaceGrid,
) -> Result<(), SurfaceError> {
    let (edits, frame) = ground_file(project, project_dir)?;
    // the views show the ground, not the counts: what the edits came to is in the build's report
    let _report = apply_ground_edits(grid, &edits, &frame, &project.scale, project.ground.edge_m);
    Ok(())
}

/// The ground edits of `edits/ground.toml` and the frame to place them with: everything applying them needs that
/// can fail, so that applying them cannot.
fn ground_file(
    project: &Project,
    project_dir: &Path,
) -> Result<(GroundEdits, MapGeo), SurfaceError> {
    Ok((GroundEdits::load(project_dir)?, MapGeo::new(project)?))
}

/// Reads the sources of `project` and decides the ground: what the map views need.
///
/// The ground edits of `edits/ground.toml` are applied on top of the decided ground, as the build applies them
/// ([`apply_ground_edits`]).
///
/// # Errors
///
/// As [`LoadedSources::open`], [`build_surfaces`] and [`SurfaceError::Edits`].
pub fn project_surfaces(
    project: &Project,
    project_dir: &Path,
    hm: &Heightmap,
) -> Result<SurfaceGrid, SurfaceError> {
    let sources = LoadedSources::open(project, project_dir, &|_| {})?;
    let mut grid = build_surfaces(project, hm, &sources.as_sources())?.grid;
    apply_ground_file(project, project_dir, &mut grid)?;
    Ok(grid)
}

/// [`project_surfaces`] for a view that must not go blank when the project's OpenStreetMap copy is missing, does
/// not cover the map or is damaged: the ground is then decided without OpenStreetMap (the land cover alone, or the
/// default ground) and the copy's error comes back beside it, for the caller to show. Nothing is made up: the
/// ground that OpenStreetMap would have given (water, rock, built-up land) is simply not there.
///
/// A damaged `edits/ground.toml` does not stop it either: the ground is then shown without the edits.
///
/// # Errors
///
/// As [`project_surfaces`], except for the copy's own errors and those of the ground edits.
pub fn project_surfaces_or_without_osm(
    project: &Project,
    project_dir: &Path,
    hm: &Heightmap,
) -> Result<(SurfaceGrid, Option<CopyError>), SurfaceError> {
    let (sources, copy_error) = match LoadedSources::open(project, project_dir, &|_| {}) {
        Ok(sources) => (sources, None),
        Err(SurfaceError::Copy(error)) => (
            LoadedSources::open_with(project, project_dir, &|_| {}, None)?,
            Some(error),
        ),
        Err(other) => return Err(other),
    };
    let mut grid = build_surfaces(project, hm, &sources.as_sources())?.grid;
    // A ground file that cannot be used leaves the view on the decided ground: the map must not depend on an edit
    // file. The reason reaches the user through the source layer, which reads the same file, and the build stops
    // on it.
    match ground_file(project, project_dir) {
        Ok((edits, frame)) => {
            // the view shows the ground, not the counts: what the edits came to is in the build's report
            let _report = apply_ground_edits(
                &mut grid,
                &edits,
                &frame,
                &project.scale,
                project.ground.edge_m,
            );
        }
        Err(error) => tracing::warn!("the ground edits are not shown: {error}"),
    }
    Ok((grid, copy_error))
}
