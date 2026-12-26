// SPDX-FileCopyrightText: 2026 Bernd Zeimetz <bernd@bzed.de>
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The objects on the terrain as boxes: what each one is, the tiles they are sorted into, and the pick of the
//! nearest thing under a ray. Everything here is on the CPU.
//!
//! The matrices, boxes and lifts come from game files and the project and are untrusted: an instance that cannot be
//! used is left out, nothing panics.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use glam::{DMat3, DVec3};
use naves_core::objects::ObjectId;

use crate::Terrain;
use crate::camera::{Camera, Ground, Ray};
use crate::terrain::{MAX_PICK_M, hit_triangle, outside};

/// A road part is flat between its corners, and the ground bulges over it: the part counts as this much higher when it is
/// compared with the ground, in the depth test and in the pick. Of the area of the road parts of a real project 0.86 %
/// lies deeper than this, and 1 % deeper than 0.39 m (24 633 parts on cells of 4 m, measured 2026-12-25).
pub(crate) const ROAD_LIFT_M: f64 = 0.43;
/// A road part never counts as nearer than this share of its distance.
pub(crate) const ROAD_NEAREST: f64 = 0.5;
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
    /// A road part or junction, which lies on the ground.
    Road,
    /// A bridge or a panel, which are rigid.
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
    /// The model that is drawn for it, or [`None`] for one that is always a box. Only buildings and props are drawn as
    /// their model, whatever they name here.
    pub model: Option<Arc<str>>,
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

/// Whether `instance` may be drawn as its model: only buildings and props have one, roads, bridges, plants and unknown
/// models stay boxes.
fn has_model(instance: &Instance) -> bool {
    instance.model.is_some() && matches!(instance.kind, StandInKind::Building | StandInKind::Prop)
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

    /// Where the ray from `origin` along `dir` (on the map) enters the box, in lengths of `dir`, and the triangle it goes
    /// through, in model space; [`None`] when it misses or starts inside.
    fn hit(&self, origin: DVec3, dir: DVec3) -> Option<(f64, [DVec3; 3])> {
        // the ray in model space keeps its parameter
        let origin = self.inverse * (origin - self.position);
        let dir = self.inverse * dir;
        let mut front: Option<(f64, [DVec3; 3])> = None;
        let mut back = f64::INFINITY;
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
                    if front.is_none_or(|(nearest, _)| t < nearest) {
                        front = Some((t, triangle));
                    }
                } else {
                    back = back.min(t);
                }
            }
        }
        // a way out before any way in: the ray starts inside
        front.filter(|&(t, _)| back >= t - SAME_M)
    }

    /// How far the ray along `dir` counts to go to this road part when it is compared with the ground; the ray meets the
    /// part as [`ModelBox::hit`] says. It is the way to the plane [`ROAD_LIFT_M`] over the one of the face. The shader does
    /// the same.
    fn raised(&self, dir: DVec3, (t, [p0, p1, p2]): (f64, [DVec3; 3])) -> f64 {
        let normal = (self.linear * (p1 - p0)).cross(self.linear * (p2 - p0));
        let normal = normal.normalize_or_zero();
        // the side the ray comes from, whichever way the matrix turns the triangle
        let normal = if normal.dot(dir) > 0.0 {
            -normal
        } else {
            normal
        };
        // how high the eye is over the plane of the face
        let above = -normal.dot(dir) * t;
        if above <= 0.0 {
            return t;
        }
        // nothing moves before the near plane of the view: a face less than 1 m away stays where it is
        t * (1.0 - ROAD_LIFT_M * normal.z.max(0.0) / above)
            .max(ROAD_NEAREST)
            .max((1.0 / above).min(1.0))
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

/// The road parts of one terrain tile, or the other instances of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// The south-west lower corner of the box their boxes fill, which may reach out of the tile.
    pub lo: DVec3,
    /// The north-east upper corner of that box.
    pub hi: DVec3,
    /// They are road parts.
    pub roads: bool,
    /// Where they are in [`Objects::instances`].
    pub range: Range<usize>,
    /// Where the ones of them that have a model are in the list of `Objects`, in the same order.
    pub(crate) models: Range<usize>,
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

/// The instances, sorted into the tiles of a terrain, the road parts first. They do not change once made.
#[derive(Clone, Debug, Default)]
pub struct Objects {
    /// Unique in the process among what differs: a clone has the same instances and keeps it.
    id: u64,
    instances: Vec<Instance>,
    /// The indexes of `instances` in the order of their keys, for [`Objects::find`].
    by_key: Vec<usize>,
    /// The box of each instance on the map, in the order of `instances`.
    bounds: Vec<(DVec3, DVec3)>,
    /// The indexes in `instances` of those that have a model, tile by tile: plants and the rest are not in here.
    models: Vec<usize>,
    tiles: Vec<Tile>,
}

impl Objects {
    /// Sorts `instances` into the tiles of `terrain`, by the middle of their boxes; one outside the map belongs to
    /// the nearest tile. Road parts and the rest get tiles of their own. Instances that cannot be used (see
    /// [`Instance::corners`]) are left out. The order within a tile is that of `instances`. `tiles` is a `&Terrain` or
    /// its [`Tiling`].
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
                let roads = instance.kind == StandInKind::Road;
                let at = (roads, index(middle.y), index(middle.x));
                Some((at, (lo, hi), instance))
            })
            .collect();
        sorted.sort_by(|(a, ..), (b, ..)| {
            let rows = a.1.total_cmp(&b.1);
            b.0.cmp(&a.0).then(rows).then(a.2.total_cmp(&b.2))
        });
        let mut objects = Objects {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            ..Objects::default()
        };
        let mut tile = None;
        for (at, (lo, hi), instance) in sorted {
            let start = objects.instances.len();
            let modelled = has_model(&instance);
            let slot = objects.models.len();
            match objects.tiles.last_mut().filter(|_| tile == Some(at)) {
                Some(t) => {
                    t.lo = t.lo.min(lo);
                    t.hi = t.hi.max(hi);
                    t.range.end += 1;
                    if modelled {
                        t.models.end += 1;
                    }
                }
                None => objects.tiles.push(Tile {
                    lo,
                    hi,
                    roads: at.0,
                    range: start..start + 1,
                    models: slot..slot + usize::from(modelled),
                }),
            }
            if modelled {
                objects.models.push(start);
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

    /// The instances that can be used, tile by tile, the road parts first. Of road parts over each other a later one is
    /// drawn over an earlier one.
    #[must_use]
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// The tiles that have instances: those of the road parts, then those of the rest.
    #[must_use]
    pub fn tiles(&self) -> &[Tile] {
        &self.tiles
    }

    /// The instances of `tile` with their boxes on the map.
    fn of(&self, tile: &Tile) -> impl DoubleEndedIterator<Item = (&Instance, (DVec3, DVec3))> {
        let instances = self.instances.get(tile.range.clone()).unwrap_or_default();
        let bounds = self.bounds.get(tile.range.clone()).unwrap_or_default();
        instances.iter().zip(bounds.iter().copied())
    }

    /// The instances of `tile` that have a model: where they are in [`Objects::instances`], with their boxes on the
    /// map.
    pub(crate) fn with_model(
        &self,
        tile: &Tile,
    ) -> impl Iterator<Item = (usize, &Instance, (DVec3, DVec3))> {
        tile.models.clone().filter_map(move |slot| {
            let index = *self.models.get(slot)?;
            Some((index, self.instances.get(index)?, *self.bounds.get(index)?))
        })
    }
}

/// A box that a ray enters.
struct Met<'a> {
    /// Metres along the ray.
    t: f64,
    /// The triangle the ray enters through, in model space.
    triangle: [DVec3; 3],
    instance: &'a Instance,
}

impl Met<'_> {
    /// Whether this one is seen and not `other`: the nearer one, and at the same place the one drawn `later`.
    fn is_over(&self, other: &Met<'_>, later: bool) -> bool {
        self.t < other.t - SAME_M || (later && self.t <= other.t + SAME_M)
    }

    /// Whether the face the ray (along `dir`) enters through looks up on the map: nearer to flat than to upright.
    fn up(&self, dir: DVec3) -> bool {
        let column = |c: [f32; 4]| DVec3::new(f64::from(c[0]), f64::from(c[1]), f64::from(c[2]));
        let [right, up, forward, _] = self.instance.matrix.map(column);
        let linear = DMat3::from_cols(right, up, forward);
        let [p0, p1, p2] = self.triangle;
        let normal = (linear * (p1 - p0)).cross(linear * (p2 - p0));
        // the side the ray comes from is the outside, whichever way the matrix turns the triangle
        let towards = if normal.dot(dir) > 0.0 { -1.0 } else { 1.0 };
        towards * normal.normalize_or_zero().z > std::f64::consts::FRAC_1_SQRT_2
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
    /// The ones that are not there any more, while the list without them is still being made: they are neither drawn nor
    /// picked.
    pub gone: Arc<BTreeSet<ObjectKey>>,
}

impl ObjectSet {
    /// `objects` drawn as strongly as `opacity` says.
    #[must_use]
    pub fn new(objects: impl Into<Arc<Objects>>, opacity: f32) -> ObjectSet {
        ObjectSet {
            objects: objects.into(),
            opacity,
            gone: Arc::default(),
        }
    }

    /// Whether anything of the set is seen.
    pub(crate) fn is_drawn(&self) -> bool {
        self.opacity > 0.0 // not a number is not drawn either
    }

    /// Whether the set lets through what is behind it. Such sets are drawn after the others, but not their road parts.
    pub(crate) fn is_faded(&self) -> bool {
        self.opacity < 1.0
    }

    /// Whether the object of `instance` is still there.
    pub(crate) fn has(&self, instance: &Instance) -> bool {
        !self.gone.contains(&instance.key)
    }

    /// The nearest box besides the road parts that the ray from `origin` along `dir` enters no later than `limit`; of
    /// those at the same place the one that is drawn last, which is the last one of [`Objects::instances`].
    fn nearest(&self, origin: DVec3, dir: DVec3, limit: f64) -> Option<Met<'_>> {
        let mut crossed: Vec<(f64, &Tile)> = self
            .objects
            .tiles
            .iter()
            .filter(|tile| !tile.roads)
            .filter_map(|tile| Some((slab(origin, dir, (tile.lo, tile.hi))?, tile)))
            .filter(|&(enter, _)| enter <= limit)
            .collect();
        crossed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut best: Option<(usize, Met<'_>)> = None;
        for (enter, tile) in crossed {
            if enter > best.as_ref().map_or(limit, |(_, met)| met.t + SAME_M) {
                break;
            }
            for (index, (instance, bounds)) in tile.range.clone().zip(self.objects.of(tile)) {
                let reach = best.as_ref().map_or(limit, |(_, met)| met.t + SAME_M);
                if slab(origin, dir, bounds).is_none_or(|enter| enter > reach) {
                    continue;
                }
                let hit = ModelBox::new(instance).and_then(|b| b.hit(origin, dir));
                let Some((t, triangle)) = hit else {
                    continue;
                };
                let met = Met {
                    t,
                    triangle,
                    instance,
                };
                let wins = |(last, best): &(usize, Met<'_>)| met.is_over(best, index > *last);
                if t <= limit && best.as_ref().is_none_or(wins) && self.has(instance) {
                    best = Some((index, met));
                }
            }
        }
        best.map(|(_, met)| met)
    }

    /// The road part that is drawn where the ray from `origin` along `dir` meets the ground, at `limit`: the last one
    /// that [counts as](ModelBox::raised) nearer.
    fn road_seen(&self, origin: DVec3, dir: DVec3, limit: f64) -> Option<Met<'_>> {
        let near =
            |bounds| slab(origin, dir, bounds).is_some_and(|enter| enter * ROAD_NEAREST <= limit);
        let tiles = self.objects.tiles.iter().rev();
        tiles
            .filter(|tile| tile.roads && near((tile.lo, tile.hi)))
            .flat_map(|tile| self.objects.of(tile).rev())
            .filter(|&(_, bounds)| near(bounds))
            .find_map(|(instance, _)| {
                let part = ModelBox::new(instance)?;
                let hit = part.hit(origin, dir)?;
                (part.raised(dir, hit) <= limit && self.has(instance)).then_some(Met {
                    t: hit.0,
                    triangle: hit.1,
                    instance,
                })
            })
    }

    /// The last road part whose footprint the ground point `at` is in.
    fn road_at(&self, at: DVec3) -> Option<&Instance> {
        let over = |(lo, hi): (DVec3, DVec3)| {
            (lo.x..=hi.x).contains(&at.x) && (lo.y..=hi.y).contains(&at.y)
        };
        let tiles = self.objects.tiles.iter().rev();
        tiles
            .filter(|tile| tile.roads && over((tile.lo, tile.hi)))
            .flat_map(|tile| self.objects.of(tile).rev())
            .filter(|&(_, bounds)| over(bounds))
            .find(|&(instance, _)| {
                ModelBox::new(instance).is_some_and(|b| b.covers(at)) && self.has(instance)
            })
            .map(|(instance, _)| instance)
    }
}

/// The objects to draw in another way.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    /// The selected ones.
    pub selected: Vec<ObjectKey>,
    /// The one under the pointer.
    pub hovered: Option<ObjectKey>,
    /// One that is not drawn at all, because it is drawn somewhere else (it is being moved). It is still picked.
    pub hidden: Option<ObjectKey>,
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
    /// The kind of the box that was hit; [`None`] for the ground and for nothing.
    pub kind: Option<StandInKind>,
    /// The ray enters a box through a face that looks up, after the turn of the object. `false` for a road part that
    /// is picked by its footprint.
    pub up: bool,
    /// Where the ray meets the terrain, also when an object is in front of it.
    pub ground: Option<DVec3>,
}

/// The nearest of the terrain and the boxes under `ray`; [`None`] when it meets neither. A box the ray starts in is not
/// hit (the camera may fly through a house), and neither is one of a set that is not drawn. Of boxes at the same place the one drawn last wins, which is the one that is
/// seen: the last one of the last set, and the faded sets are after the others.
///
/// A road part lies on the ground in the game, so it is picked as it is drawn: only where the ray meets no other box before
/// the ground, but there over ground up to 43 cm higher (`ROAD_LIFT_M`), as the ground between its corners may rise over
/// it. It is also picked where the ground point of the ray is inside its footprint, however high the ground is. Of several
/// parts the one drawn last is picked, which is the last one of the last set. Where the ray meets the ground first, the
/// point is the one of the ground.
#[must_use]
pub fn pick(ray: &Ray, terrain: &Terrain, sets: &[ObjectSet]) -> Option<Picked> {
    let dir = ray.dir.normalize_or_zero();
    if !ray.origin.is_finite() || dir == DVec3::ZERO {
        return None;
    }
    let ground = terrain.pick(ray);
    let on_ground = ground.map(|at| ((at - ray.origin).dot(dir), at));
    let limit = on_ground.map_or(MAX_PICK_M, |(t, _)| t);
    let mut nearest: Option<Met<'_>> = None;
    let drawn = || sets.iter().filter(|set| set.is_drawn());
    // in the order they are drawn
    let (faded, solid): (Vec<_>, Vec<_>) = drawn().partition(|set| set.is_faded());
    for set in solid.into_iter().chain(faded) {
        let reach = nearest
            .as_ref()
            .map_or(limit, |met| limit.min(met.t + SAME_M));
        if let Some(met) = set.nearest(ray.origin, dir, reach)
            && nearest.as_ref().is_none_or(|best| met.is_over(best, true))
        {
            nearest = Some(met);
        }
    }
    let road = || {
        let mut sets = drawn().rev();
        sets.find_map(|set| set.road_seen(ray.origin, dir, limit))
    };
    if let Some(met) = nearest.or_else(road) {
        let at_box = (met.t, ray.origin + dir * met.t);
        let (t, at) = on_ground.filter(|&(t, _)| t < met.t).unwrap_or(at_box);
        return Some(Picked {
            t,
            at,
            hit: Hit::Object(met.instance.key.clone()),
            kind: Some(met.instance.kind),
            up: met.up(dir),
            ground,
        });
    }
    let (t, at) = on_ground?;
    let road = drawn().rev().find_map(|set| set.road_at(at));
    Some(Picked {
        t,
        at,
        hit: road.map_or(Hit::Terrain, |road| Hit::Object(road.key.clone())),
        kind: road.map(|road| road.kind),
        up: false,
        ground,
    })
}
