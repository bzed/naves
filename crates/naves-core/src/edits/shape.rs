// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Applying the terrain strokes and earthwork shapes of a stage to a heightmap.

use super::{
    Attached, BrushTool, ElementId, Height, Shape, ShapeKind, Stage, Stroke, TerrainEdits,
};
use crate::heightmap::{Heightmap, MapGeo};
use crate::lot::{ring_contains, segment_distance};
use crate::project::Scale;

type Pt = (f64, f64);

/// Why an edit was not applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerrainIssue {
    /// None of the edit's geometry is on the map.
    Outside {
        /// The stroke or shape.
        id: u64,
    },
    /// The shape is attached to a way that no longer exists.
    Detached {
        /// The shape.
        id: u64,
        /// The way.
        way: ElementId,
    },
}

/// What applying the terrain edits did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TerrainReport {
    /// Strokes and shapes that changed the heightmap.
    pub applied: usize,
    /// Edits that were not applied, with the `(lat, lon)` of their first point.
    pub issues: Vec<(TerrainIssue, (f64, f64))>,
}

impl TerrainReport {
    /// Adds the counts and findings of `other`.
    pub fn merge(&mut self, other: TerrainReport) {
        self.applied += other.applied;
        self.issues.extend(other.issues);
    }
}

/// What one edit did.
enum Outcome {
    Applied,
    Outside,
    Skipped,
}

enum Item<'a> {
    Stroke(&'a Stroke),
    Shape(&'a Shape),
}

impl Item<'_> {
    fn id(&self) -> u64 {
        match self {
            Item::Stroke(s) => s.id,
            Item::Shape(s) => s.id,
        }
    }
}

/// How a shape changes the height `h` of a vertex.
#[derive(Clone, Copy)]
enum Rule {
    Set(f64),
    Min(f64),
    Max(f64),
    Add(f64),
    Ramp { from: f64, to: f64 },
}

struct Ctx<'a> {
    dem: &'a Heightmap,
    frame: &'a MapGeo,
    scale: &'a Scale,
}

/// The falloff `1 - (3t^2 - 2t^3)` for `t = d / r`, clamped to 0..1.
fn falloff(d: f64, r: f64) -> f64 {
    let t = if r > 0.0 {
        (d / r).clamp(0.0, 1.0)
    } else {
        1.0
    };
    1.0 - (3.0 * t * t - 2.0 * t * t * t)
}

fn narrow(v: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "heights are far inside the f32 range; a non-finite result is dropped by the caller"
    )]
    let v = v as f32;
    v
}

/// The grid index `v` (already floored or ceiled) clamped to `0..=max`; non-finite gives 0.
fn clamp_cell(v: f64, max: u32) -> u32 {
    if !v.is_finite() {
        return 0;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..=max, a u32, first"
    )]
    let c = v.clamp(0.0, f64::from(max)) as u32;
    c
}

fn index(size: u32, col: u32, row: u32) -> Option<usize> {
    usize::try_from(u64::from(row) * u64::from(size) + u64::from(col)).ok()
}

/// Columns and rows `(c0, c1, r0, r1)` that lie within `reach` of the box `lo..hi`.
fn window(heights: &Heightmap, lo: Pt, hi: Pt, reach: f64) -> (u32, u32, u32, u32) {
    let cell = f64::from(heights.cell_m);
    let last = heights.size.saturating_sub(1);
    let cols = |a: f64, b: f64| {
        (
            clamp_cell(((a - reach) / cell).floor(), last),
            clamp_cell(((b + reach) / cell).ceil(), last),
        )
    };
    let (c0, c1) = cols(lo.0, hi.0);
    let (r0, r1) = cols(lo.1, hi.1);
    (c0, c1, r0, r1)
}

fn bounds(points: &[Pt]) -> (Pt, Pt) {
    let mut lo = (f64::INFINITY, f64::INFINITY);
    let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &(x, y) in points {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    (lo, hi)
}

fn on_map(heights: &Heightmap, lo: Pt, hi: Pt) -> bool {
    let extent = f64::from(heights.size.saturating_sub(1)) * f64::from(heights.cell_m);
    lo.0 <= extent && lo.1 <= extent && hi.0 >= 0.0 && hi.1 >= 0.0
}

fn project_points(frame: &MapGeo, points: &[(f64, f64)]) -> Option<Vec<Pt>> {
    let mut out = Vec::with_capacity(points.len());
    for &(lat, lon) in points {
        let p = frame.to_map(lat, lon).ok()?;
        if !(p.0.is_finite() && p.1.is_finite()) {
            return None;
        }
        out.push(p);
    }
    Some(out)
}

/// Distance from `p` to the polyline, and the length along it of the nearest point.
fn nearest_on_line(at: Pt, line: &[Pt]) -> (f64, f64) {
    if let [only] = line {
        return ((at.0 - only.0).hypot(at.1 - only.1), 0.0);
    }
    let mut best = (f64::INFINITY, 0.0);
    let mut walked = 0.0;
    for pair in line.windows(2) {
        let [start, end] = pair else { continue };
        let dist = segment_distance(at, *start, *end);
        let len = (end.0 - start.0).hypot(end.1 - start.1);
        if dist < best.0 {
            let frac = if len > 0.0 {
                (((at.0 - start.0) * (end.0 - start.0) + (at.1 - start.1) * (end.1 - start.1))
                    / (len * len))
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            best = (dist, walked + frac * len);
        }
        walked += len;
    }
    best
}

fn line_length(line: &[Pt]) -> f64 {
    line.windows(2)
        .filter_map(|w| match w {
            [a, b] => Some((b.0 - a.0).hypot(b.1 - a.1)),
            _ => None,
        })
        .sum()
}

fn polyline_distance(p: Pt, line: &[Pt]) -> f64 {
    nearest_on_line(p, line).0
}

/// Whether all points lie on one line (within a millimetre), so that the ring has no inside.
fn is_collinear(ring: &[Pt]) -> bool {
    let Some(&a) = ring.first() else { return true };
    let Some(&b) = ring.iter().max_by(|p, q| {
        let dp = (p.0 - a.0).hypot(p.1 - a.1);
        let dq = (q.0 - a.0).hypot(q.1 - a.1);
        dp.total_cmp(&dq)
    }) else {
        return true;
    };
    ring.iter().all(|&p| segment_line_distance(p, a, b) < 1e-3)
}

/// Distance from `p` to the infinite line through `a` and `b` (the distance to `a` if they are one point).
fn segment_line_distance(p: Pt, a: Pt, b: Pt) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    if len > 0.0 {
        ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / len
    } else {
        (p.0 - a.0).hypot(p.1 - a.1)
    }
}

/// The centre of the ring's area, or the mean of its points if it has no area.
fn centroid(ring: &[Pt]) -> Pt {
    let (mut area2, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for (i, &(x0, y0)) in ring.iter().enumerate() {
        let (x1, y1) = ring.get((i + 1) % ring.len()).copied().unwrap_or((x0, y0));
        let cross = x0 * y1 - x1 * y0;
        area2 += cross;
        cx += (x0 + x1) * cross;
        cy += (y0 + y1) * cross;
    }
    if area2.abs() > 1e-9 {
        return (cx / (3.0 * area2), cy / (3.0 * area2));
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "a ring has at most a few thousand points"
    )]
    let n = ring.len().max(1) as f64;
    (
        ring.iter().map(|p| p.0).sum::<f64>() / n,
        ring.iter().map(|p| p.1).sum::<f64>() / n,
    )
}

/// Which height of a shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeightSlot {
    /// `target` of a pad, cut, fill or terrace.
    Target,
    /// `from` of a ramp.
    From,
    /// `to` of a ramp.
    To,
}

/// The point a height of a shape is measured at, given the shape's points in map metres: the centroid of the
/// ring for pad, cut and fill; the first point of the line for a terrace and a ramp's `from`; the last for its `to`.
/// The build resolves an `Offset` height on the DEM there.
#[must_use]
pub fn height_reference(
    kind: ShapeKind,
    slot: HeightSlot,
    pts: &[(f64, f64)],
) -> Option<(f64, f64)> {
    match (kind, slot) {
        (ShapeKind::Pad | ShapeKind::Cut | ShapeKind::Fill, HeightSlot::Target) => {
            (!pts.is_empty()).then(|| centroid(pts))
        }
        (ShapeKind::Terrace, HeightSlot::Target) | (ShapeKind::Ramp, HeightSlot::From) => {
            pts.first().copied()
        }
        (ShapeKind::Ramp, HeightSlot::To) => pts.last().copied(),
        _ => None,
    }
}

impl Ctx<'_> {
    /// The height in map metres: `Offset` on the DEM at `at`, `Level` as given.
    fn resolve(&self, height: Height, at: Pt) -> f64 {
        let hs = self.scale.height;
        match height {
            Height::Offset(v) => f64::from(self.dem.sample(at.0, at.1).height) + v * hs,
            Height::Level(v) => v * hs,
        }
    }
}

fn apply_stroke(heights: &mut Heightmap, ctx: &Ctx, stroke: &Stroke) -> Outcome {
    let Some(pts) = project_points(ctx.frame, &stroke.points) else {
        return Outcome::Outside;
    };
    let (lo, hi) = bounds(&pts);
    if !on_map(heights, lo, hi) {
        return Outcome::Outside;
    }
    let radius = stroke.radius_m * ctx.scale.horizontal;
    if !(radius > 0.0 && radius.is_finite()) {
        return Outcome::Skipped;
    }
    let strength = match stroke.tool {
        BrushTool::Raise | BrushTool::Lower => stroke.strength * ctx.scale.height,
        BrushTool::Smooth | BrushTool::Flatten => stroke.strength.clamp(0.0, 1.0),
    };
    let first = pts.first().copied().unwrap_or((0.0, 0.0));
    let level0 = f64::from(heights.sample(first.0, first.1).height);
    let cell = f64::from(heights.cell_m);
    let mean_radius = (radius / 4.0).max(cell);
    let reach_cells = clamp_cell((mean_radius / cell).ceil(), heights.size);
    let (col0, col1, row0, row1) = window(heights, lo, hi, radius);
    let mut updates = Vec::new();
    for row in row0..=row1 {
        for col in col0..=col1 {
            let at = (f64::from(col) * cell, f64::from(row) * cell);
            let dist = polyline_distance(at, &pts);
            let share = falloff(dist, radius);
            if share <= 0.0 {
                continue;
            }
            let Some(slot) = index(heights.size, col, row) else {
                continue;
            };
            let Some(&here) = heights.h.get(slot) else {
                continue;
            };
            let here = f64::from(here);
            let new = match stroke.tool {
                BrushTool::Raise => here + strength * share,
                BrushTool::Lower => here - strength * share,
                BrushTool::Smooth => {
                    let m =
                        mean_within(heights, col, row, reach_cells, mean_radius).unwrap_or(here);
                    here + (m - here) * strength * share
                }
                BrushTool::Flatten => here + (level0 - here) * strength * share,
            };
            updates.push((slot, new));
        }
    }
    write(heights, &updates);
    Outcome::Applied
}

/// The mean height of the vertices within `radius` metres of (`col`, `row`).
fn mean_within(heights: &Heightmap, col: u32, row: u32, reach: u32, radius: f64) -> Option<f64> {
    let cell = f64::from(heights.cell_m);
    let (mut sum, mut n) = (0.0, 0_u32);
    let last = i64::from(heights.size) - 1;
    let reach = i64::from(reach);
    let limit = radius * radius * (1.0 + 1e-9);
    for dr in -reach..=reach {
        for dc in -reach..=reach {
            let (c, r) = (i64::from(col) + dc, i64::from(row) + dr);
            if !(0..=last).contains(&c) || !(0..=last).contains(&r) {
                continue;
            }
            // the offsets are small integers: exact in f64
            #[expect(
                clippy::cast_precision_loss,
                reason = "offsets are at most a few thousand"
            )]
            let (dx, dy) = (dc as f64 * cell, dr as f64 * cell);
            if dx * dx + dy * dy > limit {
                continue;
            }
            let (Ok(c), Ok(r)) = (u32::try_from(c), u32::try_from(r)) else {
                continue;
            };
            let i = index(heights.size, c, r)?;
            sum += f64::from(*heights.h.get(i)?);
            n += 1;
        }
    }
    (n > 0).then(|| sum / f64::from(n))
}

fn write(heights: &mut Heightmap, updates: &[(usize, f64)]) {
    for &(i, v) in updates {
        let v = narrow(v);
        if v.is_finite()
            && let Some(slot) = heights.h.get_mut(i)
        {
            *slot = v;
        }
    }
}

/// The rule of the shape and the geometry it acts on, or `None` if the shape lacks what its kind needs.
fn shape_rule(ctx: &Ctx, shape: &Shape, pts: &[Pt]) -> Option<Rule> {
    let hs = ctx.scale.height;
    let depth = || shape.height_m.map(|h| h * hs);
    Some(match shape.kind {
        ShapeKind::Pad | ShapeKind::Cut | ShapeKind::Fill => {
            let t = ctx.resolve(shape.target?, centroid(pts));
            match shape.kind {
                ShapeKind::Pad => Rule::Set(t),
                ShapeKind::Cut => Rule::Min(t),
                _ => Rule::Max(t),
            }
        }
        ShapeKind::Mound | ShapeKind::Embankment => Rule::Add(depth()?),
        ShapeKind::Pit | ShapeKind::Ditch => Rule::Add(-depth()?),
        ShapeKind::Terrace => Rule::Set(ctx.resolve(shape.target?, *pts.first()?)),
        ShapeKind::Ramp => Rule::Ramp {
            from: ctx.resolve(shape.from?, *pts.first()?),
            to: ctx.resolve(shape.to?, *pts.last()?),
        },
    })
}

fn apply_shape(
    heights: &mut Heightmap,
    ctx: &Ctx,
    shape: &Shape,
    held: &mut [bool],
    mark_held: bool,
) -> Outcome {
    let source = if shape.kind.is_area() {
        &shape.ring
    } else {
        &shape.line
    };
    let Some(pts) = project_points(ctx.frame, source) else {
        return Outcome::Outside;
    };
    let (lo, hi) = bounds(&pts);
    if !on_map(heights, lo, hi) {
        return Outcome::Outside;
    }
    let area = shape.kind.is_area();
    if pts.len() < if area { 3 } else { 2 } || (area && is_collinear(&pts)) {
        return Outcome::Skipped;
    }
    let Some(rule) = shape_rule(ctx, shape, &pts) else {
        return Outcome::Skipped;
    };
    let hz = ctx.scale.horizontal;
    let blend = shape.blend_m * hz;
    let half = if area {
        0.0
    } else {
        shape.width_m.unwrap_or(0.0) * hz / 2.0
    };
    let mut closed = pts.clone();
    if area && let Some(&first) = pts.first() {
        closed.push(first);
    }
    let total = line_length(&pts);
    let cell = f64::from(heights.cell_m);
    let (c0, c1, r0, r1) = window(heights, lo, hi, half + blend);
    let mut updates = Vec::new();
    let mut core = Vec::new();
    for row in r0..=r1 {
        for col in c0..=c1 {
            let p = (f64::from(col) * cell, f64::from(row) * cell);
            // the distance outside the core (0 inside) and the length along a line
            let (outside, along) = if area {
                if ring_contains(&closed, p) {
                    (0.0, 0.0)
                } else {
                    (polyline_distance(p, &closed), 0.0)
                }
            } else {
                let (d, along) = nearest_on_line(p, &pts);
                ((d - half).max(0.0), along)
            };
            let weight = if outside <= 0.0 {
                1.0
            } else if blend > 0.0 {
                falloff(outside, blend)
            } else {
                0.0
            };
            if weight <= 0.0 {
                continue;
            }
            let Some(i) = index(heights.size, col, row) else {
                continue;
            };
            let Some(&h) = heights.h.get(i) else { continue };
            let h = f64::from(h);
            let target = match rule {
                Rule::Set(t) => t,
                Rule::Min(t) => h.min(t),
                Rule::Max(t) => h.max(t),
                Rule::Add(d) => h + d,
                Rule::Ramp { from, to } => {
                    let t = if total > 0.0 {
                        (along / total).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    from + (to - from) * t
                }
            };
            updates.push((i, h + (target - h) * weight));
            if outside <= 0.0 {
                core.push(i);
            }
        }
    }
    write(heights, &updates);
    if mark_held {
        for i in core {
            if let Some(slot) = held.get_mut(i) {
                *slot = true;
            }
        }
    }
    Outcome::Applied
}

/// Applies the strokes and shapes of `stage` to `heights`, in ascending id order, and returns what happened
/// and the held mask.
///
/// Positions in `edits` are projected with `frame`; radii, widths and blends are multiplied by
/// `scale.horizontal` and heights by `scale.height`. An `Offset` height is relative to `dem` (the DEM as
/// sampled, never an edited map) at the shape's reference point. The mask has `size * size` entries, south
/// row first, and is true inside the core of the shapes of the `Ground` stage (all false for `Finish`).
/// `way_exists` says whether the way a shape is attached to is still there.
///
/// An edit with no geometry on the map is reported as [`TerrainIssue::Outside`], a shape of a missing way as
/// [`TerrainIssue::Detached`]; neither changes the heights. The edits are untrusted: nothing here panics.
pub fn apply_terrain_edits(
    heights: &mut Heightmap,
    dem: &Heightmap,
    edits: &TerrainEdits,
    stage: Stage,
    frame: &MapGeo,
    scale: &Scale,
    way_exists: &dyn Fn(ElementId) -> bool,
) -> (TerrainReport, Vec<bool>) {
    let cells = usize::try_from(u64::from(heights.size) * u64::from(heights.size)).unwrap_or(0);
    let mut held = vec![false; cells];
    let mut report = TerrainReport::default();
    if heights.h.len() != cells {
        return (report, held);
    }
    let ctx = Ctx { dem, frame, scale };
    let mut items: Vec<Item> = edits
        .strokes
        .iter()
        .filter(|s| s.stage == stage)
        .map(Item::Stroke)
        .chain(
            edits
                .shapes
                .iter()
                .filter(|s| s.stage == stage)
                .map(Item::Shape),
        )
        .collect();
    items.sort_by_key(Item::id);
    for item in items {
        let (id, first, outcome) = match item {
            Item::Stroke(s) => (s.id, s.points.first().copied(), None),
            Item::Shape(s) => {
                let first = if s.kind.is_area() {
                    s.ring.first()
                } else {
                    s.line.first()
                };
                (s.id, first.copied(), Some(s))
            }
        };
        let position = first.unwrap_or((0.0, 0.0));
        let result = match (item, outcome) {
            (_, Some(shape)) => {
                if let Some(Attached::Way(way)) = shape.attached
                    && !way_exists(way)
                {
                    report
                        .issues
                        .push((TerrainIssue::Detached { id, way }, position));
                    continue;
                }
                apply_shape(heights, &ctx, shape, &mut held, stage == Stage::Ground)
            }
            (Item::Stroke(stroke), None) => apply_stroke(heights, &ctx, stroke),
            (Item::Shape(_), None) => Outcome::Skipped,
        };
        match result {
            Outcome::Applied => report.applied += 1,
            Outcome::Outside => report.issues.push((TerrainIssue::Outside { id }, position)),
            Outcome::Skipped => {}
        }
    }
    (report, held)
}
