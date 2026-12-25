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
use naves_core::catalog::shape::MAX_COORDINATE_M;
use naves_core::flat::{Point, hull, smallest_rect};

use super::entrances::{self, Building};

/// The body of a building is what stands between these heights over the zero.
const BODY_M: (f64, f64) = (0.3, 2.5);
/// A smaller outline is no building.
const MIN_AREA_M2: f64 = 9.0;
/// A lower model is no building.
const MIN_HEIGHT_M: f64 = 1.8;
/// A model that is longer, wider or higher is no building, and no grid is made for it.
const MAX_EXTENT_M: f64 = 300.0;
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
    if !in_bounds(&centre) {
        return Err(format!(
            "its bounding centre is not a number or lies more than {MAX_COORDINATE_M} m out"
        ));
    }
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
    if !from.positions.iter().all(in_bounds) {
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
    let [cx, _, cz] = centre;
    Ok(Mesh {
        positions: from
            .positions
            .iter()
            .map(|[x, y, z]| [x + cx, *y, z + cz])
            .collect(),
        triangles: from.triangles.clone(),
        selections,
    })
}

fn in_bounds(point: &[f32; 3]) -> bool {
    point
        .iter()
        .all(|c| c.is_finite() && f64::from(*c).abs() <= MAX_COORDINATE_M)
}

/// The outline, the foundation and the entrances of a model; None when it is no building: it has no body
/// between 0.3 and 2.5 m, is under 9 m² or 1.8 m, or is larger than any building.
///
/// Indices that point past the mesh are passed over.
#[must_use]
pub fn shape_of(m: &Meshes) -> Option<Shape> {
    let points = lifted(&m.collision, m.lift)?;
    let road = match &m.roadway {
        Some(mesh) => road(mesh, &lifted(mesh, m.lift)?),
        None => Vec::new(),
    };
    let (low, high) = extent(points.iter())?;
    if (0..3).any(|axis| at(&high, axis) - at(&low, axis) > MAX_EXTENT_M) {
        return None;
    }

    let doors = doors(&m.collision);
    let parts = parts(&m.collision, &points, &doors);
    let body: Vec<Vec<Point>> = parts
        .iter()
        .filter(|part| !part.door && part.high > BODY_M.0 && part.low < BODY_M.1)
        .map(|part| hull(&part.plan()))
        .collect();
    let outline = hull(&body.concat());
    let rect = smallest_rect(&outline)?;
    if area(&outline) < MIN_AREA_M2 || at(&high, 1) < MIN_HEIGHT_M {
        return None;
    }

    let found = entrances::find(Building {
        bounds: (low, high),
        body: &body,
        parts,
        road,
        doors: &doors,
        points: &points,
    })?;
    Some(Shape {
        rect,
        outline,
        height: at(&high, 1),
        depth: (-at(&low, 1)).max(0.0),
        floor: found.floor,
        entrances: found.entrances,
        enterable: found.enterable,
    })
}

/// The points of a mesh over the author's zero; None when one is not a number or too far out.
fn lifted(mesh: &Mesh, lift: f32) -> Option<Vec<[f64; 3]>> {
    let ok = lift.is_finite() && mesh.positions.iter().all(in_bounds);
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
fn doors(mesh: &Mesh) -> BTreeMap<String, BTreeSet<u32>> {
    let mut doors: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for s in mesh.selections.iter().filter(|s| is_door_name(&s.name)) {
        let door = doors.entry(s.name.to_ascii_lowercase()).or_default();
        if s.triangles.is_empty() {
            door.extend(&s.vertices);
        } else {
            door.extend(corners(mesh, &s.triangles).flatten());
        }
    }
    doors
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
        let corners = self.triangles.iter().flatten();
        corners.map(|[x, _, z]| (*x, *z)).collect()
    }

    /// The outline of the part cut at the height `y`, empty where it does not reach.
    pub(super) fn cut(&self, y: f64) -> Vec<Point> {
        if self.low >= y || self.high <= y {
            return Vec::new();
        }
        let mut points = Vec::new();
        for [a, b, c] in &self.triangles {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                // a corner at `y` counts as under it, so that it is met by the edge that goes up from it
                if (at(from, 1) <= y) != (at(to, 1) <= y) {
                    let part = (y - at(from, 1)) / (at(to, 1) - at(from, 1));
                    let on = |axis| at(from, axis) + part * (at(to, axis) - at(from, axis));
                    points.push((on(0), on(2)));
                }
            }
        }
        hull(&points)
    }
}

/// The parts of the collision mesh: the selections `Component…`. A part with over half of its points in one
/// door selection is a door.
fn parts(mesh: &Mesh, points: &[[f64; 3]], doors: &BTreeMap<String, BTreeSet<u32>>) -> Vec<Part> {
    let mut parts = Vec::new();
    for s in &mesh.selections {
        let is_part = s
            .name
            .get(..9)
            .is_some_and(|start| start.eq_ignore_ascii_case("component"));
        if !is_part {
            continue;
        }
        let used: BTreeSet<u32> = corners(mesh, &s.triangles).flatten().collect();
        let triangles: Vec<[[f64; 3]; 3]> = corners(mesh, &s.triangles)
            .filter_map(|[a, b, c]| {
                let point = |i: u32| points.get(usize::try_from(i).ok()?).copied();
                Some([point(a)?, point(b)?, point(c)?])
            })
            .collect();
        if let Some((low, high)) = extent(triangles.iter().flatten()) {
            parts.push(Part {
                low: at(&low, 1),
                high: at(&high, 1),
                door: doors
                    .values()
                    .any(|door| 2 * used.intersection(door).count() > used.len()),
                triangles,
            });
        }
    }
    parts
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
