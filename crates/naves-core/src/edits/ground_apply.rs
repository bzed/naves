// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Replaying `edits/ground.toml` on the ground grid.
//!
//! Strokes and areas are projected with the map's frame and turned into cell spans by
//! [`SurfaceGrid::stroke_spans`](crate::surface::SurfaceGrid::stroke_spans) and
//! [`SurfaceGrid::polygon_spans`](crate::surface::SurfaceGrid::polygon_spans), so an edit lands on exactly the
//! cells a lot or a road would. The eraser (`class = "auto"`) puts back the class the cells had before the
//! first edit, which is why their classes are copied once, and only when some edit asks for them.

use super::ground::{ClassSet, EdgeSet, GroundEdit, GroundEdits};
use crate::heightmap::MapGeo;
use crate::project::Scale;
use crate::surface::{RowSpan, SurfaceClass, SurfaceGrid, edge_units};

/// What applying the ground edits did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GroundReport {
    /// Strokes and areas that changed at least one cell.
    pub applied: usize,
    /// Edits that cover no cell of this map, in ascending id order. They stay in the file and apply again when
    /// the map covers them.
    pub off_map: Vec<u64>,
    /// Edits one of whose positions cannot be projected, in ascending id order. They change nothing.
    pub unprojected: Vec<u64>,
}

/// The classes of every cell of `grid`, south row first: what the eraser puts back. One entry per cell, so the
/// indices stay aligned with the grid.
fn classes_of(grid: &SurfaceGrid) -> Vec<SurfaceClass> {
    let cells = usize::try_from(u64::from(grid.size) * u64::from(grid.size)).unwrap_or(0);
    (0..cells)
        .map(|index| grid.class_of(index).unwrap_or(SurfaceClass::Grass))
        .collect()
}

/// Whether an edit of `edits` erases, so that the classes have to be copied first.
fn any_erased(edits: &GroundEdits) -> bool {
    let erased = |class: Option<ClassSet>| class == Some(ClassSet::Auto);
    edits
        .strokes
        .iter()
        .map(|stroke| stroke.class)
        .chain(edits.areas.iter().map(|area| area.class))
        .any(erased)
}

/// The map positions of `points`; `None` if one of them cannot be projected.
fn project(frame: &MapGeo, points: &[(f64, f64)]) -> Option<Vec<(f64, f64)>> {
    let mut out = Vec::with_capacity(points.len());
    for &(lat, lon) in points {
        let point = frame.to_map(lat, lon).ok()?;
        if !(point.0.is_finite() && point.1.is_finite()) {
            return None;
        }
        out.push(point);
    }
    Some(out)
}

/// The cells `edit` covers on `grid`; `None` if a position of it cannot be projected.
fn spans_of(
    grid: &SurfaceGrid,
    edit: GroundEdit<'_>,
    frame: &MapGeo,
    scale: &Scale,
) -> Option<Vec<RowSpan>> {
    match edit {
        GroundEdit::Stroke(stroke) => {
            let mut line = project(frame, &stroke.points)?;
            // a one-point stroke brushes the cells around its point
            if line.len() == 1
                && let Some(&only) = line.first()
            {
                line.push(only);
            }
            Some(grid.stroke_spans(&line, 2.0 * stroke.radius_m * scale.horizontal))
        }
        GroundEdit::Area(area) => {
            let ring = project(frame, &area.ring)?;
            Some(grid.polygon_spans(&ring, &[]))
        }
    }
}

/// The edge width an edit gives a cell, in steps of [`EDGE_STEP_M`](crate::surface::EDGE_STEP_M).
fn edge_units_of(edge: EdgeSet, default_edge_m: f64) -> u8 {
    match edge {
        EdgeSet::Metres(metres) => edge_units(metres),
        EdgeSet::Auto => edge_units(default_edge_m),
    }
}

/// Applies the ground edits of `edits` to `grid`, in ascending id order, later ones winning.
///
/// Positions are projected with `frame`, and a stroke's brush is `radius_m` times `scale.horizontal` map metres
/// wide, as a brush of `edits/terrain.toml` is. A class edit marks its cells as edited; the eraser puts back the
/// class the cell had before the first edit and clears the mark. An edit that sets only the edge changes neither
/// the class nor the mark, so the palette of a tile is not disturbed by it. `default_edge_m` is the project's
/// `[ground] edge_m`, which is what `"auto"` puts back.
///
/// Nothing here panics on the edits: a position that cannot be projected is reported in
/// [`GroundReport::unprojected`], an edit that covers no cell of the map in [`GroundReport::off_map`], and
/// neither changes `grid`. The edits themselves are never modified.
#[must_use]
pub fn apply_ground_edits(
    grid: &mut SurfaceGrid,
    edits: &GroundEdits,
    frame: &MapGeo,
    scale: &Scale,
    default_edge_m: f64,
) -> GroundReport {
    let base = any_erased(edits).then(|| classes_of(grid));
    let mut report = GroundReport::default();
    for edit in edits.in_order() {
        let id = edit.id();
        let (class, edge) = match edit {
            GroundEdit::Stroke(stroke) => (stroke.class, stroke.edge_m),
            GroundEdit::Area(area) => (area.class, area.edge_m),
        };
        let Some(spans) = spans_of(grid, edit, frame, scale) else {
            report.unprojected.push(id);
            continue;
        };
        if spans.is_empty() {
            report.off_map.push(id);
            continue;
        }
        for span in spans {
            for col in span.from..span.to {
                let Some(index) = grid.cell_index(col, span.row) else {
                    continue;
                };
                match class {
                    Some(ClassSet::Class(class)) => {
                        grid.set_class(index, class);
                        grid.mark_edited(index);
                    }
                    Some(ClassSet::Auto) => {
                        if let Some(class) = base.as_ref().and_then(|base| base.get(index)) {
                            grid.set_class(index, *class);
                        }
                        grid.clear_edited(index);
                    }
                    None => {}
                }
                if let Some(edge) = edge {
                    grid.set_edge(index, edge_units_of(edge, default_edge_m));
                }
            }
        }
        report.applied += 1;
    }
    report
}
