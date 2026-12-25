// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The objects on the terrain as boxes: what each one is, the tiles they are sorted into, and the pick of the
//! nearest thing under a ray. Everything here is on the CPU.
//!
//! The matrices, boxes and lifts come from game files and the project and are untrusted: an instance that cannot be
//! used is left out, nothing panics.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use glam::{DMat3, DVec3};
use naves_core::objects::ObjectId;

use crate::Terrain;
use crate::camera::{Camera, Ground, Ray};
use crate::terrain::{MAX_PICK_M, hit_triangle, outside};

/// A box hit no further than this behind the terrain hit still wins: a road lies on the ground.
const ON_GROUND_M: f64 = 0.05;
/// Hits closer together than this are one place (the two sides of a box without thickness).
const SAME_M: f64 = 1e-6;
/// The faces of a box as corner indexes (see [`ModelBox::corners`]), counter-clockwise seen from outside.
const FACES: [[usize; 4]; 6] = [
    [0, 1, 2, 3],
    [4, 7, 6, 5],
    [0, 4, 5, 1],
    [1, 5, 6, 2],
    [2, 6, 7, 3],
    [3, 7, 4, 0],
];

/// Which object a box stands for.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ObjectKey {
    /// An object the build placed.
    Built(ObjectId),
    /// A model the user placed, by the id of its entry.
    Placed(u64),
    /// A bridge replacement, by the id of its entry.
    Bridge(u64),
}

/// What kind of thing a box stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandInKind {
    /// A road part, junction or panel.
    Road,
    /// A bridge.
    Bridge,
    /// A building.
    Building,
    /// A tree, bush or clutter.
    Plant,
    /// Everything else.
    Prop,
    /// A model nothing is known about.
    Unknown,
}

/// One object as a box.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    /// Which object it is.
    pub key: ObjectKey,
    /// Takes a point of the model (x right, y up, z forward) to the map (east, north, up), column by column.
    pub matrix: [[f32; 4]; 4],
    /// The lowest corner of the box in model space.
    pub bbox_min: [f32; 3],
    /// The highest corner of the box in model space.
    pub bbox_max: [f32; 3],
    /// What kind of thing it is.
    pub kind: StandInKind,
    /// Metres added to the height of the box at each of its four upright edges, in the order (min x, min z),
    /// (max x, min z), (max x, max z), (min x, max z) of model space: a road part lies on the ground. 0 for what is
    /// rigid. The top and bottom faces are two triangles each, split between the first and third edge.
    pub lift: [f32; 4],
}

impl Instance {
    /// The eight corners of the box on the map, lifted: the four at the bottom (model y lowest) in the order of
    /// `lift`, then the four above them in the same order. [`None`] for an instance that cannot be used: a value that
    /// is not finite, or a matrix without an inverse.
    #[must_use]
    pub fn corners(&self) -> Option<[DVec3; 8]> {
        let b = ModelBox::new(self)?;
        Some(b.corners.map(|c| b.linear * c + b.position))
    }

    /// The box as a corner and three sides, for the GPU.
    pub(crate) fn frame(&self) -> Option<Frame> {
        let ModelBox {
            linear,
            position,
            lo,
            hi,
            ..
        } = ModelBox::new(self)?;
        let size = hi - lo;
        Some(Frame {
            origin: linear * lo + position,
            sides: [
                linear.x_axis * size.x,
                linear.y_axis * size.y,
                linear.z_axis * size.z,
            ],
            mirrored: linear.determinant() < 0.0,
        })
    }
}

/// A box on the map before it is lifted.
pub(crate) struct Frame {
    /// The corner at the lowest model x, y and z.
    pub(crate) origin: DVec3,
    /// The sides from there along model x, y and z.
    pub(crate) sides: [DVec3; 3],
    /// The matrix swaps left and right: what turns counter-clockwise in the model turns clockwise on the map.
    pub(crate) mirrored: bool,
}

/// The box of an instance in its model space.
struct ModelBox {
    /// The turn and scale of the matrix.
    linear: DMat3,
    /// Its position on the map.
    position: DVec3,
    inverse: DMat3,
    /// Its lowest and highest corner in model space, without the lifts.
    lo: DVec3,
    hi: DVec3,
    /// The corners in model space, lifted, in the order of [`Instance::corners`].
    corners: [DVec3; 8],
}

impl ModelBox {
    fn new(instance: &Instance) -> Option<ModelBox> {
        let column = |c: [f32; 4]| DVec3::new(f64::from(c[0]), f64::from(c[1]), f64::from(c[2]));
        let [right, up, forward, position] = instance.matrix.map(column);
        let linear = DMat3::from_cols(right, up, forward);
        let det = linear.determinant();
        if !det.is_finite() || det.abs() < 1e-12 || !position.is_finite() {
            return None;
        }
        let inverse = linear.inverse();
        let min = DVec3::from_array(instance.bbox_min.map(f64::from));
        let max = DVec3::from_array(instance.bbox_max.map(f64::from));
        if !inverse.is_finite() || !min.is_finite() || !max.is_finite() {
            return None;
        }
        let (lo, hi) = (min.min(max), min.max(max));
        let mut corners = [DVec3::ZERO; 8];
        let edges = [(lo.x, lo.z), (hi.x, lo.z), (hi.x, hi.z), (lo.x, hi.z)];
        let (bottom, top) = corners.split_at_mut(4);
        for (((bottom, top), (cx, cz)), lift) in
            bottom.iter_mut().zip(top).zip(edges).zip(instance.lift)
        {
            if !lift.is_finite() {
                return None;
            }
            let up = inverse * DVec3::new(0.0, 0.0, f64::from(lift));
            *bottom = DVec3::new(cx, lo.y, cz) + up;
            *top = DVec3::new(cx, hi.y, cz) + up;
        }
        Some(ModelBox {
            linear,
            position,
            inverse,
            lo,
            hi,
            corners,
        })
    }

    /// The box on the map with its sides along the axes that holds all of it.
    fn bounds(&self) -> (DVec3, DVec3) {
        self.corners
            .iter()
            .fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), &c| {
                let p = self.linear * c + self.position;
                (lo.min(p), hi.max(p))
            })
    }

    /// Where the ray from `origin` along `dir` (on the map) enters the box, in lengths of `dir`; [`None`] when it
    /// misses or starts inside.
    fn hit(&self, origin: DVec3, dir: DVec3) -> Option<f64> {
        // the ray in model space keeps its parameter
        let origin = self.inverse * (origin - self.position);
        let dir = self.inverse * dir;
        let (mut front, mut back) = (f64::INFINITY, f64::INFINITY);
        for face in FACES {
            let [Some(&first), Some(&second), Some(&third), Some(&fourth)] =
                face.map(|i| self.corners.get(i))
            else {
                continue;
            };
            for triangle in [[first, second, third], [first, third, fourth]] {
                let Some(t) = hit_triangle(origin, dir, triangle).filter(|&t| t >= 0.0) else {
                    continue;
                };
                let [p0, p1, p2] = triangle;
                if dir.dot((p1 - p0).cross(p2 - p0)) < 0.0 {
                    front = front.min(t);
                } else {
                    back = back.min(t);
                }
            }
        }
        // a way out before any way in: the ray starts inside
        (front.is_finite() && back >= front - SAME_M).then_some(front)
    }

    /// Whether the map point `at` is inside the footprint of the box: its sides in model x and z.
    fn covers(&self, at: DVec3) -> bool {
        let at = self.inverse * (at - self.position);
        let (lo, hi) = (self.lo, self.hi);
        (lo.x..=hi.x).contains(&at.x) && (lo.z..=hi.z).contains(&at.z)
    }
}

/// Where the ray enters the box from `lo` to `hi` (0 when it starts inside), or [`None`] when it misses.
fn slab(origin: DVec3, dir: DVec3, (lo, hi): (DVec3, DVec3)) -> Option<f64> {
    // a box without thickness is still met
    let (lo, hi) = (lo - DVec3::splat(1e-3), hi + DVec3::splat(1e-3));
    let (mut enter, mut leave) = (0.0_f64, MAX_PICK_M);
    for (o, d, lo, hi) in [
        (origin.x, dir.x, lo.x, hi.x),
        (origin.y, dir.y, lo.y, hi.y),
        (origin.z, dir.z, lo.z, hi.z),
    ] {
        if d == 0.0 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let (a, b) = ((lo - o) / d, (hi - o) / d);
        enter = enter.max(a.min(b));
        leave = leave.min(a.max(b));
    }
    (enter <= leave).then_some(enter)
}

/// The instances of one terrain tile.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// The south-west lower corner of the box their boxes fill, which may reach out of the tile.
    pub lo: DVec3,
    /// The north-east upper corner of that box.
    pub hi: DVec3,
    /// Where they are in [`Objects::instances`].
    pub range: Range<usize>,
}

/// How a terrain is cut into tiles, without the terrain itself: enough to make [`Objects`] on another thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tiling {
    /// The side of a tile in metres.
    pub tile_m: f64,
    /// The number of tiles along one side of the map.
    pub count: u32,
}

impl From<&Terrain> for Tiling {
    fn from(terrain: &Terrain) -> Tiling {
        terrain.tiling()
    }
}

/// The number the next [`Objects`] get as their identity (a counter, nothing else is shared). 0 is the empty ones.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The instances, sorted into the tiles of a terrain. They do not change once made.
#[derive(Clone, Debug, Default)]
pub struct Objects {
    /// Unique in the process among what differs: a clone has the same instances and keeps it.
    id: u64,
    instances: Vec<Instance>,
    /// The indexes of `instances` in the order of their keys, for [`Objects::find`].
    by_key: Vec<usize>,
    /// The box of each instance on the map, in the order of `instances`.
    bounds: Vec<(DVec3, DVec3)>,
    tiles: Vec<Tile>,
}

impl Objects {
    /// Sorts `instances` into the tiles of `terrain`, by the middle of their boxes; one outside the map belongs to
    /// the nearest tile. Instances that cannot be used (see [`Instance::corners`]) are left out. The order within a
    /// tile is that of `instances`. `tiles` is a `&Terrain` or its [`Tiling`].
    #[must_use]
    pub fn new(instances: Vec<Instance>, tiles: impl Into<Tiling>) -> Objects {
        let Tiling { tile_m, count } = tiles.into();
        let last = f64::from(count.max(1) - 1);
        let index = |v: f64| (v / tile_m).floor().clamp(0.0, last);
        let mut sorted: Vec<_> = instances
            .into_iter()
            .filter_map(|instance| {
                let (lo, hi) = ModelBox::new(&instance)?.bounds();
                let middle = (lo + hi) / 2.0;
                Some(((index(middle.y), index(middle.x)), (lo, hi), instance))
            })
            .collect();
        sorted.sort_by(|a, b| a.0.0.total_cmp(&b.0.0).then(a.0.1.total_cmp(&b.0.1)));
        let mut objects = Objects {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            ..Objects::default()
        };
        let mut tile = None;
        for (at, (lo, hi), instance) in sorted {
            let start = objects.instances.len();
            match objects.tiles.last_mut().filter(|_| tile == Some(at)) {
                Some(t) => {
                    t.lo = t.lo.min(lo);
                    t.hi = t.hi.max(hi);
                    t.range.end += 1;
                }
                None => objects.tiles.push(Tile {
                    lo,
                    hi,
                    range: start..start + 1,
                }),
            }
            tile = Some(at);
            objects.bounds.push((lo, hi));
            objects.instances.push(instance);
        }
        let key = |&i: &usize| objects.instances.get(i).map(|instance| &instance.key);
        let mut by_key: Vec<usize> = (0..objects.instances.len()).collect();
        // stable: the instances of one key stay in their order
        by_key.sort_by(|a, b| key(a).cmp(&key(b)));
        objects.by_key = by_key;
        objects
    }

    /// The identity of these instances: two with the same one hold the same.
    #[must_use]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Where the instances of the object `key` are in [`Objects::instances`].
    pub fn find(&self, key: &ObjectKey) -> impl Iterator<Item = usize> {
        let order = |&i: &usize| self.instances.get(i).map(|instance| instance.key.cmp(key));
        let start = self
            .by_key
            .partition_point(|i| order(i) == Some(std::cmp::Ordering::Less));
        self.by_key
            .iter()
            .skip(start)
            .take_while(move |i| order(i) == Some(std::cmp::Ordering::Equal))
            .copied()
    }

    /// The instances that can be used, tile by tile.
    #[must_use]
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// The tiles that have instances.
    #[must_use]
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// The nearest box that the ray from `origin` along `dir` enters no later than `limit`.
    fn nearest(&self, origin: DVec3, dir: DVec3, limit: f64) -> Option<(f64, &Instance)> {
        let mut crossed: Vec<(f64, &Tile)> = self
            .tiles
            .iter()
            .filter_map(|tile| Some((slab(origin, dir, (tile.lo, tile.hi))?, tile)))
            .filter(|&(enter, _)| enter <= limit)
            .collect();
        crossed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best: Option<(f64, &Instance)> = None;
        for (enter, tile) in crossed {
            let reach = best.map_or(limit, |(t, _)| t);
            if enter > reach {
                break;
            }
            let instances = self.instances.get(tile.range.clone()).unwrap_or_default();
            let bounds = self.bounds.get(tile.range.clone()).unwrap_or_default();
            for (instance, &bounds) in instances.iter().zip(bounds) {
                let reach = best.map_or(limit, |(t, _)| t);
                if slab(origin, dir, bounds).is_none_or(|enter| enter > reach) {
                    continue;
                }
                let Some(t) = ModelBox::new(instance).and_then(|b| b.hit(origin, dir)) else {
                    continue;
                };
                if t <= limit && best.is_none_or(|(b, _)| t < b) {
                    best = Some((t, instance));
                }
            }
        }
        best
    }

    /// The road part whose footprint the ground point `at` is in; the first of them, tile by tile.
    fn road_at(&self, at: DVec3) -> Option<&Instance> {
        let over = |(lo, hi): (DVec3, DVec3)| {
            (lo.x..=hi.x).contains(&at.x) && (lo.y..=hi.y).contains(&at.y)
        };
        self.tiles
            .iter()
            .filter(|tile| over((tile.lo, tile.hi)))
            .flat_map(|tile| {
                let instances = self.instances.get(tile.range.clone()).unwrap_or_default();
                let bounds = self.bounds.get(tile.range.clone()).unwrap_or_default();
                instances.iter().zip(bounds)
            })
            .find(|&(instance, &bounds)| {
                instance.kind == StandInKind::Road
                    && over(bounds)
                    && ModelBox::new(instance).is_some_and(|b| b.covers(at))
            })
            .map(|(instance, _)| instance)
    }
}

/// The indexes of the `tiles` that the view of `camera` can see (`aspect` is width over height): a tile is left out
/// when its box is entirely beyond one side of the view.
#[must_use]
pub fn visible_tiles(camera: &Camera, aspect: f64, tiles: &[Tile]) -> Vec<usize> {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    let half_v = (camera.fov_y / 2.0).tan();
    if !camera.eye.is_finite() || !half_v.is_finite() || half_v <= 0.0 {
        return Vec::new();
    }
    let basis = [camera.right(), camera.up(), camera.direction()];
    let half = (half_v * aspect, half_v);
    tiles
        .iter()
        .enumerate()
        .filter(|(_, tile)| !outside(tile.lo, tile.hi, camera.eye, basis, half))
        .map(|(index, _)| index)
        .collect()
}

/// Instances that are drawn and picked together, with one opacity.
#[derive(Clone, Debug)]
pub struct ObjectSet {
    /// The instances.
    pub objects: Arc<Objects>,
    /// How strongly they are drawn, 0 (not at all) to 1.
    pub opacity: f32,
}

/// The objects to draw in another way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    /// The selected ones.
    pub selected: Vec<ObjectKey>,
    /// The one under the pointer.
    pub hovered: Option<ObjectKey>,
}

/// What is under a ray.
#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// The ground.
    Terrain,
    /// An object.
    Object(ObjectKey),
    /// Nothing.
    None,
}

/// The nearest thing under a ray.
#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    /// Metres along the ray.
    pub t: f64,
    /// The point that was hit.
    pub at: DVec3,
    /// What was hit.
    pub hit: Hit,
    /// Where the ray meets the terrain, also when an object is in front of it.
    pub ground: Option<DVec3>,
}

/// The nearest of the terrain and the boxes under `ray`; [`None`] when it meets neither. A box hit up to 5 cm behind
/// the terrain wins over it (a road lies on the ground), and a box the ray starts in is not hit (the camera may fly
/// through a house). A road part is also hit where the ground point of the ray is inside its footprint: the ground
/// between its corners may rise above its box. Of the same place in several `sets` the first one wins.
#[must_use]
pub fn pick(ray: &Ray, terrain: &Terrain, sets: &[&Objects]) -> Option<Picked> {
    let dir = ray.dir.normalize_or_zero();
    if !ray.origin.is_finite() || dir == DVec3::ZERO {
        return None;
    }
    let ground = terrain.pick(ray);
    let ground_t = ground.map(|at| (at - ray.origin).dot(dir));
    let limit = ground_t.map_or(MAX_PICK_M, |t| t + ON_GROUND_M);
    let mut nearest: Option<(f64, &Instance)> = None;
    for objects in sets {
        let reach = nearest.map_or(limit, |(t, _)| t);
        if let Some(hit) = objects.nearest(ray.origin, dir, reach)
            && nearest.is_none_or(|(t, _)| hit.0 < t)
        {
            nearest = Some(hit);
        }
    }
    if let Some((t, instance)) = nearest {
        return Some(Picked {
            t,
            at: ray.origin + dir * t,
            hit: Hit::Object(instance.key.clone()),
            ground,
        });
    }
    let at = ground?;
    let hit = sets
        .iter()
        .find_map(|objects| objects.road_at(at))
        .map_or(Hit::Terrain, |road| Hit::Object(road.key.clone()));
    Some(Picked {
        t: ground_t?,
        at,
        hit,
        ground,
    })
}
