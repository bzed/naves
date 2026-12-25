// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Outline, foundation and entrances of a building model, from its collision mesh and its floors.
//!
//! The method is that of `docs/research/2026-12-24-buildings-study.md`, section 3.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use dayzmake_core::odol::{
    MeshLods, Odol, OdolMesh, RESOLUTION_GEOMETRY, RESOLUTION_ROADWAY, ReadOptions,
};
use naves_core::buildings::Shape;
use naves_core::catalog::shape::{MAX_COORDINATE_M, sane};
use naves_core::flat::{Point, hull, smallest_rect};
use thiserror::Error;

use super::entrances::{self, Building, Turn};
use super::grid::Budget;

/// The body of a building is what stands between these heights over the zero.
const BODY_M: (f64, f64) = (0.3, 2.5);
/// A smaller outline is no building.
const MIN_AREA_M2: f64 = 9.0;
/// A lower model is no building.
const MIN_HEIGHT_M: f64 = 1.8;
/// A model that is longer, wider or higher is no building, and no grid is made for it.
pub(super) const MAX_EXTENT_M: f64 = 300.0;
/// The sides of the walls show a direction when at least this part of their length agrees on it.
const CLEAR_DIRECTION: f64 = 0.1;
/// The work for one model, see [`Budget`]. The largest model of the game needs 25 million, a tenth of it.
const MAX_WORK: u64 = 250_000_000;
/// The work for one triangle of a selection.
const TRIANGLE_WORK: usize = 10;
/// A triangle whose normal has at least this part upwards is level enough for a floor.
const LEVEL_NORMAL: f64 = 0.7;

/// The meshes of a model that its shape is read from.
#[derive(Debug, Clone, PartialEq)]
pub struct Meshes {
    /// The Geometry LOD: what stops a player.
    pub collision: Mesh,
    /// The Roadway LOD: what a player walks on.
    pub roadway: Option<Mesh>,
    /// What to add to every y to get the height over the author's zero: the bounding centre of a model that
    /// is centred by itself, else 0. The x and z of the meshes count from the author's zero already.
    pub lift: f32,
}

/// Vertices, triangles and named selections of one LOD.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    /// The vertices.
    pub positions: Vec<[f32; 3]>,
    /// The triangles, as indices into `positions`.
    pub triangles: Vec<[u32; 3]>,
    /// The named selections.
    pub selections: Vec<Selection>,
}

/// A named selection of a [`Mesh`]. Many models fill only one of the two lists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    /// The name, as the file has it.
    pub name: String,
    /// Indices into the positions.
    pub vertices: Vec<u32>,
    /// Indices into the triangles.
    pub triangles: Vec<u32>,
}

/// Reads the meshes of a binarized model; None when it has no collision mesh.
///
/// # Errors
/// A text saying what is wrong with the file: it cannot be read, a coordinate is not a number or more than
/// [`MAX_COORDINATE_M`] out, or an index points past the mesh.
pub fn meshes(bytes: &[u8]) -> Result<Option<Meshes>, String> {
    let wanted = MeshLods::Resolutions(vec![RESOLUTION_GEOMETRY, RESOLUTION_ROADWAY]);
    let odol = Odol::read_with(&mut Cursor::new(bytes), &ReadOptions::new().meshes(wanted))
        .map_err(|e| e.to_string())?;
    if let Some(why) = odol.lods.iter().find_map(|lod| lod.mesh_error.as_ref()) {
        return Err(format!("its collision mesh or its floors: {why}"));
    }
    let centre = if odol.auto_center {
        odol.bounding_center
    } else {
        [0.0; 3]
    };
    let Some(collision) = odol.geometry() else {
        return Ok(None);
    };
    Ok(Some(Meshes {
        collision: mesh(collision, centre).map_err(|why| format!("its collision mesh: {why}"))?,
        roadway: odol
            .roadway()
            .map(|m| mesh(m, centre))
            .transpose()
            .map_err(|why| format!("its floors: {why}"))?,
        lift: centre[1],
    }))
}

/// The part of `from` that is needed, checked, and moved by the x and z of `centre`.
fn mesh(from: &OdolMesh, centre: [f32; 3]) -> Result<Mesh, String> {
    let [cx, cy, cz] = centre;
    let moved = |lift: f32| -> Vec<[f32; 3]> {
        let points = from.positions.iter();
        points.map(|[x, y, z]| [x + cx, y + lift, z + cz]).collect()
    };
    let positions = moved(0.0);
    if !(sane(&positions) && sane(&moved(cy))) {
        return Err(format!(
            "a vertex is not a number or lies more than {MAX_COORDINATE_M} m out"
        ));
    }
    let known = |indices: &[u32], count: usize| {
        let mut all = indices.iter();
        all.all(|i| usize::try_from(*i).is_ok_and(|i| i < count))
    };
    let vertices = from.positions.len();
    if !from.triangles.iter().all(|t| known(t, vertices)) {
        return Err("a face has a vertex that is not there".to_string());
    }
    let mut selections = Vec::with_capacity(from.selections.len());
    for s in &from.selections {
        if !(known(&s.vertices, vertices) && known(&s.triangles, from.triangles.len())) {
            return Err(format!(
                "the selection {:?} has a vertex or a face that is not there",
                s.name
            ));
        }
        selections.push(Selection {
            name: s.name.clone(),
            vertices: s.vertices.clone(),
            triangles: s.triangles.clone(),
        });
    }
    Ok(Mesh {
        positions,
        triangles: from.triangles.clone(),
        selections,
    })
}

/// The model has so many large parts, floors or doors that reading its shape is given up. No model of the game
/// comes near that: the largest needs a tenth of the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the model has too many large parts to read its shape")]
pub struct TooMuchWork;

/// [`checked_shape_of`], with None also for [`TooMuchWork`].
#[must_use]
pub fn shape_of(m: &Meshes) -> Option<Shape> {
    checked_shape_of(m).unwrap_or_default()
}

/// The outline, the foundation and the entrances of a model; None when it is no building: it has no body
/// between 0.3 and 2.5 m, is under 9 m² or 1.8 m, or is larger than any building.
///
/// Indices that point past the mesh are passed over.
///
/// # Errors
/// [`TooMuchWork`], so that the time for a hostile model is bounded.
pub fn checked_shape_of(m: &Meshes) -> Result<Option<Shape>, TooMuchWork> {
    let budget = Budget::new(MAX_WORK);
    let Some(points) = lifted(&m.collision, m.lift) else {
        return Ok(None);
    };
    let road = match &m.roadway {
        Some(mesh) => match lifted(mesh, m.lift) {
            Some(points) => road(mesh, &points),
            None => return Ok(None),
        },
        None => Vec::new(),
    };
    let doors = doors(&m.collision, &budget)?;
    for door in doors.values() {
        // so does the smallest rectangle around it
        budget.spend(door.len().saturating_mul(door.len()))?;
    }
    let parts = parts(&m.collision, &points, &doors, &budget)?;
    let body: Vec<Vec<Point>> = parts
        .iter()
        .filter(|part| !part.door && part.high > BODY_M.0 && part.low < BODY_M.1)
        .map(|part| solid(&part.plan()))
        .collect();
    let outline = hull(&body.concat());
    // the smallest rectangle compares every side with every corner
    budget.spend(outline.len().saturating_mul(outline.len()))?;
    let (Some(rect), Some((low, high))) = (smallest_rect(&outline), extent(points.iter())) else {
        return Ok(None);
    };
    let (low, high) = (at(&low, 1), at(&high, 1));
    if area(&outline) < MIN_AREA_M2 || high < MIN_HEIGHT_M || high - low > MAX_EXTENT_M {
        return Ok(None);
    }

    let building = Building {
        turn: Turn::to(main_direction(&body, rect.along)),
        parts,
        road,
        doors: &doors,
        points,
    };
    let Some(found) = entrances::find(building, &budget)? else {
        return Ok(None);
    };
    Ok(Some(Shape {
        rect,
        outline,
        height: high,
        depth: (-low).max(0.0),
        floor: found.floor,
        entrances: found.entrances,
        enterable: found.enterable,
    }))
}

/// The direction that most sides of `polygons` run along or square to, by their length; `else_to` when there is
/// none, as for a round building.
fn main_direction(polygons: &[Vec<Point>], else_to: Point) -> Point {
    // Four times the angle is the same for a side, its reverse and what is square to it.
    let mut sum = (0.0, 0.0);
    let mut whole = 0.0;
    for polygon in polygons {
        for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            let (x, z) = (b.0 - a.0, b.1 - a.1);
            let length = x.hypot(z);
            let (sin, cos) = (4.0 * z.atan2(x)).sin_cos();
            sum = (sum.0 + length * cos, sum.1 + length * sin);
            whole += length;
        }
    }
    if sum.0.hypot(sum.1) < CLEAR_DIRECTION * whole {
        return else_to;
    }
    let (sin, cos) = (sum.1.atan2(sum.0) / 4.0).sin_cos();
    (cos, sin)
}

/// The hull of `points`; a sheet without thickness gets one, so that it stands in the way like a thin wall.
pub(super) fn solid(points: &[Point]) -> Vec<Point> {
    const THIN_M: f64 = 0.001;
    let flat = hull(points);
    if !flat.is_empty() {
        return flat;
    }
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let thick: Vec<Point> = points
        .iter()
        .flat_map(|p| corners.map(|(x, z)| (p.0 + x * THIN_M, p.1 + z * THIN_M)))
        .collect();
    hull(&thick)
}

/// The points of a mesh over the author's zero; None when one is not a number or too far out.
fn lifted(mesh: &Mesh, lift: f32) -> Option<Vec<[f64; 3]>> {
    let ok = lift.is_finite() && sane(&mesh.positions);
    ok.then(|| {
        mesh.positions
            .iter()
            .map(|[x, y, z]| {
                [
                    f64::from(*x),
                    f64::from(*y) + f64::from(lift),
                    f64::from(*z),
                ]
            })
            .collect()
    })
}

pub(super) fn at(point: &[f64; 3], axis: usize) -> f64 {
    point.get(axis).copied().unwrap_or_default()
}

/// The lowest and the highest value on each axis; None without a point.
pub(super) fn extent<'a>(
    points: impl Iterator<Item = &'a [f64; 3]>,
) -> Option<([f64; 3], [f64; 3])> {
    points.fold(None, |bounds, p| {
        let (low, high) = bounds.unwrap_or((*p, *p));
        Some((
            std::array::from_fn(|axis| at(&low, axis).min(at(p, axis))),
            std::array::from_fn(|axis| at(&high, axis).max(at(p, axis))),
        ))
    })
}

pub(super) fn area(polygon: &[Point]) -> f64 {
    let next = polygon.iter().cycle().skip(1);
    let twice: f64 = polygon
        .iter()
        .zip(next)
        .map(|(a, b)| a.0 * b.1 - b.0 * a.1)
        .sum();
    twice / 2.0
}

/// Whether a selection of this name is a door: `^(doors?|gate|vrata|dvere)[_a-z]*\d*$`, in any case.
fn is_door_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
    ["door", "gate", "vrata", "dvere"]
        .iter()
        .any(|start| name.starts_with(start))
        && name.chars().all(|c| c == '_' || c.is_ascii_lowercase())
}

/// The corners of the triangles with these indices.
fn corners<'a>(mesh: &'a Mesh, triangles: &'a [u32]) -> impl Iterator<Item = [u32; 3]> + 'a {
    triangles
        .iter()
        .filter_map(|t| mesh.triangles.get(usize::try_from(*t).ok()?).copied())
}

/// The vertices of each door selection, by its name in lower case.
fn doors(mesh: &Mesh, budget: &Budget) -> Result<BTreeMap<String, BTreeSet<u32>>, TooMuchWork> {
    let mut doors: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for s in mesh.selections.iter().filter(|s| is_door_name(&s.name)) {
        budget.spend(s.triangles.len().saturating_mul(TRIANGLE_WORK))?;
        let door = doors.entry(s.name.to_ascii_lowercase()).or_default();
        if s.triangles.is_empty() {
            door.extend(&s.vertices);
        } else {
            door.extend(corners(mesh, &s.triangles).flatten());
        }
    }
    Ok(doors)
}

/// One convex part of the collision mesh.
pub(super) struct Part {
    triangles: Vec<[[f64; 3]; 3]>,
    low: f64,
    high: f64,
    door: bool,
}

impl Part {
    /// All its corners, seen from above.
    fn plan(&self) -> Vec<Point> {
        self.corners().map(|[x, _, z]| (*x, *z)).collect()
    }

    /// The outline of what the part has between two heights, empty when that is nothing.
    pub(super) fn between(&self, low: f64, high: f64) -> Vec<Point> {
        if self.low >= high || self.high <= low {
            return Vec::new();
        }
        let mut points = Vec::new();
        for [a, b, c] in &self.triangles {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                if (low..=high).contains(&at(from, 1)) {
                    points.push((at(from, 0), at(from, 2)));
                }
                points.extend([low, high].iter().filter_map(|y| crossing(from, to, *y)));
            }
        }
        solid(&points)
    }

    pub(super) fn turned(&mut self, turn: Turn) {
        for corner in self.triangles.iter_mut().flatten() {
            *corner = turn.space(*corner);
        }
    }

    /// How much work a cut is.
    pub(super) fn size(&self) -> usize {
        self.triangles.len() * 3
    }

    /// All corners.
    pub(super) fn corners(&self) -> impl Iterator<Item = &[f64; 3]> {
        self.triangles.iter().flatten()
    }
}

/// Where the edge between two corners crosses the height `y`. A corner at `y` counts as under it, so that it is
/// met by the edge that goes up from it.
fn crossing(from: &[f64; 3], to: &[f64; 3], y: f64) -> Option<Point> {
    ((at(from, 1) <= y) != (at(to, 1) <= y)).then(|| {
        let part = (y - at(from, 1)) / (at(to, 1) - at(from, 1));
        let on = |axis| at(from, axis) + part * (at(to, axis) - at(from, axis));
        (on(0), on(2))
    })
}

/// The parts of the collision mesh: the selections `Component…`. A part with over half of its points in one
/// door selection is a door.
fn parts(
    mesh: &Mesh,
    points: &[[f64; 3]],
    doors: &BTreeMap<String, BTreeSet<u32>>,
    budget: &Budget,
) -> Result<Vec<Part>, TooMuchWork> {
    let mut parts = Vec::new();
    for s in &mesh.selections {
        let is_part = s
            .name
            .get(..9)
            .is_some_and(|start| start.eq_ignore_ascii_case("component"));
        if !is_part {
            continue;
        }
        // Before the copy: many parts can name the same triangles.
        budget.spend(s.triangles.len().saturating_mul(TRIANGLE_WORK))?;
        let used: BTreeSet<u32> = corners(mesh, &s.triangles).flatten().collect();
        let triangles: Vec<[[f64; 3]; 3]> = corners(mesh, &s.triangles)
            .filter_map(|[a, b, c]| {
                let point = |i: u32| points.get(usize::try_from(i).ok()?).copied();
                Some([point(a)?, point(b)?, point(c)?])
            })
            .collect();
        budget.spend(used.len() * doors.len())?;
        if let Some((low, high)) = extent(triangles.iter().flatten()) {
            parts.push(Part {
                low: at(&low, 1),
                high: at(&high, 1),
                door: doors
                    .values()
                    .any(|door| 2 * used.iter().filter(|i| door.contains(i)).count() > used.len()),
                triangles,
            });
        }
    }
    Ok(parts)
}

/// A triangle of the floors.
pub(super) struct Tread {
    /// Seen from above, counter-clockwise.
    pub(super) plan: Vec<Point>,
    corner: [f64; 3],
    normal: [f64; 3],
    pub(super) low: f64,
    pub(super) high: f64,
}

impl Tread {
    /// The height at `p`, for a `p` near the triangle.
    pub(super) fn height(&self, p: Point) -> f64 {
        let [x, y, z] = self.corner;
        let [nx, ny, nz] = self.normal;
        (y - (nx * (p.0 - x) + nz * (p.1 - z)) / ny).clamp(self.low, self.high)
    }

    pub(super) fn turned(&mut self, turn: Turn) {
        for p in &mut self.plan {
            *p = turn.plane(*p);
        }
        self.corner = turn.space(self.corner);
        self.normal = turn.space(self.normal);
    }

    pub(super) fn is_level(&self) -> bool {
        let [x, y, z] = self.normal;
        y.abs() > LEVEL_NORMAL * x.hypot(y).hypot(z)
    }
}

/// The triangles of the floors that are seen from above.
fn road(mesh: &Mesh, points: &[[f64; 3]]) -> Vec<Tread> {
    let mut treads = Vec::new();
    for [a, b, c] in &mesh.triangles {
        let point = |i: &u32| points.get(usize::try_from(*i).ok()?).copied();
        let (Some(a), Some(b), Some(c)) = (point(a), point(b), point(c)) else {
            continue;
        };
        let plan = hull(&[(a[0], a[2]), (b[0], b[2]), (c[0], c[2])]);
        let [ux, uy, uz]: [f64; 3] = std::array::from_fn(|i| at(&b, i) - at(&a, i));
        let [vx, vy, vz]: [f64; 3] = std::array::from_fn(|i| at(&c, i) - at(&a, i));
        let normal = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
        if !plan.is_empty() && normal[1].abs() > 0.0 {
            treads.push(Tread {
                plan,
                corner: a,
                normal,
                low: a[1].min(b[1]).min(c[1]),
                high: a[1].max(b[1]).max(c[1]),
            });
        }
    }
    treads
}
